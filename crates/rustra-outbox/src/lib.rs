//! One-step workers for a transactional PostgreSQL outbox and inbox.
mod inbox;
mod offset;
pub use inbox::{Failure, Handler};
pub use offset::Offset;
use rustra_events::{Error as Transport, Event, MAX_BYTES, Publisher, Retry, valid_name};
use rustra_sqlx::{DataError, Database, PgConnection, Tx, sqlx};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::timeout;

pub const SCHEMA: &str = include_str!("../schema.sql");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("messaging storage failure")]
    Storage(#[from] DataError),
    #[error(transparent)]
    Transport(#[from] Transport),
    #[error("publication lease superseded")]
    Superseded,
}
impl From<sqlx::Error> for Error {
    fn from(value: sqlx::Error) -> Self {
        Self::Storage(value.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Idle,
    Sent,
    Scheduled,
    Applied,
    Duplicate,
    Dead,
}

#[derive(Clone)]
pub struct Store {
    db: Database,
    queue: String,
    retry: Retry,
    capacity: i64,
    deadline: Duration,
}

impl Store {
    pub fn new(db: Database, queue: &str, retry: Retry, capacity: u32) -> Result<Self, Error> {
        if !valid_name(queue) || capacity == 0 {
            return Err(Transport::Invalid.into());
        }
        Ok(Self {
            db,
            queue: queue.into(),
            retry,
            capacity: capacity.into(),
            deadline: Duration::from_secs(8),
        })
    }
    /// The lease includes an extra second for durable completion.
    pub fn publish_timeout(mut self, deadline: Duration) -> Result<Self, Error> {
        if !(Duration::from_millis(100)..=Duration::from_secs(60)).contains(&deadline) {
            return Err(Transport::Invalid.into());
        }
        self.deadline = deadline;
        Ok(self)
    }
    /// For bootstrap. Production deployments can include SCHEMA in their migrations.
    pub async fn install(&self) -> Result<(), Error> {
        sqlx::raw_sql(SCHEMA).execute(self.db.pool()).await?;
        Ok(())
    }
    pub async fn pending(&self) -> Result<i64, Error> {
        Ok(
            sqlx::query_scalar("SELECT pending FROM rustra_queues WHERE queue=$1")
                .bind(&self.queue)
                .fetch_optional(self.db.pool())
                .await?
                .unwrap_or(0),
        )
    }
    /// Propagate errors to the outer transaction. A full queue returns Constraint.
    pub async fn enqueue(&self, tx: &mut Tx<'_>, event: &Event) -> Result<(), DataError> {
        // A named future keeps the operation Send even when the caller
        // is itself an async transaction closure in an HTTP handler.
        let result = self.insert(tx.connection(), event).await;
        if result.is_err() {
            tx.mark_rollback_only();
        }
        result
    }

    async fn insert(
        &self,
        conn: &mut rustra_sqlx::PgConnection,
        event: &Event,
    ) -> Result<(), DataError> {
        let body = event.encode().map_err(|_| DataError::InvalidInput)?;
        // Keep the reservation and insert in one statement. The queue row
        // stays locked until commit, including for concurrent publishers.
        let result = sqlx::query(
            "WITH reserved AS (
                INSERT INTO rustra_queues AS q VALUES ($1,1)
                ON CONFLICT(queue) DO UPDATE SET pending=q.pending+1 WHERE q.pending < $2
                RETURNING queue
             )
             INSERT INTO rustra_outbox(queue,event_id,body) SELECT queue,$3,$4 FROM reserved",
        )
        .bind(&self.queue)
        .bind(self.capacity)
        .bind(event.id())
        .bind(body)
        .execute(conn)
        .await?;
        if result.rows_affected() != 1 {
            return Err(DataError::Constraint);
        }
        Ok(())
    }

    /// Run one publication at a time. Stop taking new work on shutdown, finish
    /// the current attempt, and leave interrupted claims for lease recovery.
    pub async fn run_until(
        &self,
        publisher: &mut dyn Publisher,
        stop: impl Future<Output = ()>,
    ) -> Result<(), Error> {
        tokio::pin!(stop);
        let mut idle = false;
        loop {
            tokio::select! {
                biased;
                _=&mut stop=>return Ok(()),
                _=async {if idle {tokio::time::sleep(Duration::from_millis(200)).await;}}=>{}
            }
            let step = timeout(
                self.deadline + Duration::from_secs(30),
                self.publish_one(publisher),
            )
            .await
            .map_err(|_| DataError::Timeout)??;
            idle = step == Outcome::Idle;
        }
    }

    /// Claim one due record without holding a connection across network I/O.
    /// Dropping this future leaves an expiring lease. The attempt fences late writers.
    pub async fn publish_one(&self, publisher: &mut dyn Publisher) -> Result<Outcome, Error> {
        let row:Option<(String,Vec<u8>,i32)>=sqlx::query_as(
            "WITH candidate AS (
                SELECT event_id FROM rustra_outbox WHERE queue=$1 AND state='pending' AND due<=clock_timestamp()
                ORDER BY due,event_id LIMIT 1 FOR UPDATE SKIP LOCKED)
            UPDATE rustra_outbox AS o SET attempts=attempts+1,
                due=clock_timestamp()+$2*interval '1 millisecond'
            FROM candidate AS c WHERE o.queue=$1 AND o.event_id=c.event_id
            RETURNING o.event_id,o.body,o.attempts")
            .bind(&self.queue).bind(self.deadline.as_secs_f64()*1000.0+1000.0)
            .fetch_optional(self.db.pool()).await?;
        let Some((id, body, attempt)) = row else {
            return Ok(Outcome::Idle);
        };
        let limit = i32::from(self.retry.attempts());
        let (outcome, state, reason) = if attempt > limit {
            (Outcome::Dead, "dead", "unconfirmed")
        } else {
            match timeout(self.deadline, publisher.publish(&body)).await {
                Ok(Ok(())) => (Outcome::Sent, "sent", ""),
                Ok(Err(Transport::Invalid)) => (Outcome::Dead, "dead", "invalid"),
                _ if attempt >= limit => (Outcome::Dead, "dead", "publish_exhausted"),
                _ => (Outcome::Scheduled, "pending", ""),
            }
        };
        let mut tx = self.db.pool().begin().await?;
        let wait = self.retry.delay(attempt as u16).as_secs_f64();
        let finished=sqlx::query("UPDATE rustra_outbox SET state=$4,due=clock_timestamp()+$5*interval '1 second',
              attempts=least(attempts,$6) WHERE queue=$1 AND event_id=$2 AND attempts=$3 AND state='pending'")
            .bind(&self.queue).bind(&id).bind(attempt).bind(state).bind(wait).bind(limit).execute(&mut *tx).await?;
        if finished.rows_affected() != 1 {
            return Err(Error::Superseded);
        }
        if outcome != Outcome::Scheduled {
            sqlx::query("UPDATE rustra_queues SET pending=pending-1 WHERE queue=$1")
                .bind(&self.queue)
                .execute(&mut *tx)
                .await?;
        }
        if outcome == Outcome::Dead {
            self.dead(&mut tx, "", &id, &body, attempt.min(limit), reason)
                .await?;
        }
        tx.commit().await.map_err(|_| DataError::Commit)?;
        Ok(outcome)
    }

    async fn dead(
        &self,
        conn: &mut PgConnection,
        subscriber: &str,
        id: &str,
        body: &[u8],
        attempt: i32,
        reason: &str,
    ) -> Result<(), Error> {
        sqlx::query("INSERT INTO rustra_dead_letters (queue,subscriber,event_id,fingerprint,body,attempts,reason)
          VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING")
          .bind(&self.queue).bind(subscriber).bind(id).bind(Sha256::digest(body).to_vec())
          .bind(&body[..body.len().min(MAX_BYTES)]).bind(attempt).bind(reason)
          .execute(conn).await?;
        Ok(())
    }
}
