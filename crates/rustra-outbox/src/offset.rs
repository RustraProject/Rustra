use super::{Store, sqlx};
use rustra_events::{Checkpoint, Error, async_trait, valid_name};
use rustra_sqlx::PgPool;

pub struct Offset {
    pool: PgPool,
    queue: String,
    subscriber: String,
    partition: i32,
}

impl Store {
    /// Each queue must identify one stable topic on one cluster.
    pub fn offset(&self, subscriber: &str, partition: i32) -> Result<Offset, Error> {
        if !valid_name(subscriber) || partition < 0 {
            return Err(Error::Invalid);
        }
        Ok(Offset {
            pool: self.db.pool().clone(),
            queue: self.queue.clone(),
            subscriber: subscriber.into(),
            partition,
        })
    }
}

#[async_trait]
impl Checkpoint for Offset {
    async fn load(&self) -> Result<i64, Error> {
        sqlx::query("INSERT INTO rustra_offsets VALUES ($1,$2,$3,0) ON CONFLICT DO NOTHING")
            .bind(&self.queue)
            .bind(&self.subscriber)
            .bind(self.partition)
            .execute(&self.pool)
            .await
            .map_err(|_| Error::Checkpoint)?;
        sqlx::query_scalar("SELECT next_offset FROM rustra_offsets WHERE queue=$1 AND subscriber=$2 AND partition_id=$3")
            .bind(&self.queue).bind(&self.subscriber).bind(self.partition).fetch_one(&self.pool).await.map_err(|_|Error::Checkpoint)
    }
    async fn advance(&self, current: i64, next: i64) -> Result<(), Error> {
        if next <= current {
            return Err(Error::Checkpoint);
        }
        let result=sqlx::query("UPDATE rustra_offsets SET next_offset=$5 WHERE queue=$1 AND subscriber=$2 AND partition_id=$3 AND next_offset=$4")
            .bind(&self.queue).bind(&self.subscriber).bind(self.partition).bind(current).bind(next)
            .execute(&self.pool).await.map_err(|_|Error::Checkpoint)?;
        if result.rows_affected() != 1 {
            return Err(Error::Checkpoint);
        }
        Ok(())
    }
}
