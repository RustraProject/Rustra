//! Transactional checkpoints for stable, ordered input snapshots.
use rustra_sqlx::{DataError, PgConnection, PgPool, sqlx};
use std::{ops::Range, time::Duration};

pub const SCHEMA: &str = include_str!("../schema.sql");

#[async_trait::async_trait]
pub trait Chunk: Send + Sync {
    /// Write effects through this connection. The range is half open.
    async fn apply(&self, conn: &mut PgConnection, range: Range<i64>) -> Result<(), DataError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Busy,
    Advanced(i64),
    Complete,
}

#[derive(Clone)]
pub struct Batch {
    pool: PgPool,
    name: String,
    size: i64,
    deadline: Duration,
}

impl Batch {
    /// A name must identify one immutable snapshot across all restarts.
    pub async fn open(
        pool: PgPool,
        name: &str,
        total: i64,
        size: u32,
        deadline: Duration,
    ) -> Result<Self, DataError> {
        if name.trim().is_empty()
            || name.len() > 128
            || name.contains('\0')
            || total < 0
            || !(1..=10_000).contains(&size)
            || deadline.is_zero()
            || deadline > Duration::from_secs(3600)
        {
            return Err(DataError::InvalidInput);
        }
        let existing: i64 = sqlx::query_scalar(
            "INSERT INTO rustra_batches AS b(batch_name,total) VALUES($1,$2)
           ON CONFLICT(batch_name) DO UPDATE SET batch_name=b.batch_name RETURNING total",
        )
        .bind(name)
        .bind(total)
        .fetch_one(&pool)
        .await?;
        if existing != total {
            return Err(DataError::Conflict);
        }
        Ok(Self {
            pool,
            name: name.into(),
            size: i64::from(size),
            deadline,
        })
    }
    pub async fn checkpoint(&self) -> Result<i64, DataError> {
        Ok(
            sqlx::query_scalar("SELECT cursor_pos FROM rustra_batches WHERE batch_name=$1")
                .bind(&self.name)
                .fetch_one(&self.pool)
                .await?,
        )
    }
    /// Dropping this future rolls back both the writes and the cursor.
    pub async fn step(&self, chunk: &dyn Chunk) -> Result<Progress, DataError> {
        let mut tx = self.pool.begin().await?;
        let row:Option<(i64,i64)>=sqlx::query_as(
          "SELECT cursor_pos,total FROM rustra_batches WHERE batch_name=$1 FOR UPDATE SKIP LOCKED")
          .bind(&self.name).fetch_optional(&mut *tx).await?;
        let Some((start, total)) = row else {
            return Ok(Progress::Busy);
        };
        if start == total {
            return Ok(Progress::Complete);
        }
        let end = total.min(start.saturating_add(self.size));
        tokio::time::timeout(self.deadline, chunk.apply(&mut tx, start..end))
            .await
            .map_err(|_| DataError::Timeout)??;
        sqlx::query("UPDATE rustra_batches SET cursor_pos=$2 WHERE batch_name=$1")
            .bind(&self.name)
            .bind(end)
            .execute(&mut *tx)
            .await?;
        tx.commit().await.map_err(|_| DataError::Commit)?;
        Ok(Progress::Advanced(end))
    }
}
