//! Durable PostgreSQL workers for P13 events. All times are Unix milliseconds.
use rustra_events::{Event, FutureExt, Retry, valid_name};
use rustra_sqlx::{
    DataError, PgConnection, PgPool, Postgres,
    sqlx::{self, Acquire, Transaction},
};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::timeout;

pub const SCHEMA: &str = include_str!("../schema.sql");

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid job or queue configuration")]
    Invalid,
    #[error("idempotency key already belongs to a different job")]
    Conflict,
    #[error("job queue is full")]
    Full,
    #[error(transparent)]
    Database(#[from] DataError),
}
impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Database(e.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Running,
    Succeeded,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub key: String,
    pub state: State,
    pub attempts: u16,
}

/// Return an error to roll back this attempt. Perform all durable business
/// writes through the supplied connection, without transaction control.
#[async_trait::async_trait]
pub trait Handler: Send + Sync {
    async fn handle(
        &self,
        conn: &mut PgConnection,
        event: &Event,
        attempt: u16,
    ) -> Result<(), DataError>;
}

#[derive(Clone)]
pub struct Queue {
    pool: PgPool,
    name: String,
    retry: Retry,
    capacity: u32,
    deadline: Duration,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Queue {
    pub fn new(
        pool: PgPool,
        name: &str,
        retry: Retry,
        capacity: u32,
        deadline: Duration,
    ) -> Result<Self, Error> {
        if !valid_name(name)
            || capacity == 0
            || deadline.as_millis() == 0
            || deadline > Duration::from_secs(3600)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            pool,
            name: name.into(),
            retry,
            capacity,
            deadline,
            clock: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64
            }),
        })
    }
    pub fn with_clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }
    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
    pub async fn install(&self) -> Result<(), Error> {
        sqlx::raw_sql(SCHEMA).execute(&self.pool).await?;
        Ok(())
    }
    pub async fn enqueue(&self, key: &str, event: &Event) -> Result<bool, Error> {
        let mut tx = self.pool.begin().await?;
        let inserted = self.enqueue_in(&mut tx, key, event).await?;
        tx.commit().await?;
        Ok(inserted)
    }

    /// The key remains reserved after completion. Retransmission may carry a
    /// new transport UUID but must have the same schema, version and payload.
    pub async fn enqueue_in(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        key: &str,
        event: &Event,
    ) -> Result<bool, Error> {
        if !valid_name(key) {
            return Err(Error::Invalid);
        }
        let body = event.encode().map_err(|_| Error::Invalid)?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,1542))")
            .bind(&self.name)
            .execute(&mut **tx)
            .await?;
        let existing: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT body FROM rustra_jobs WHERE queue=$1 AND job_key=$2")
                .bind(&self.name)
                .bind(key)
                .fetch_optional(&mut **tx)
                .await?;
        if let Some(bytes) = existing {
            let original = Event::decode(&bytes).map_err(|_| Error::Invalid)?;
            let payload = |ev: &Event| {
                ev.read::<serde_json::Value>(event.schema(), event.version())
                    .map_err(|_| Error::Conflict)
            };
            return if payload(&original)? == payload(event)? {
                Ok(false)
            } else {
                Err(Error::Conflict)
            };
        }
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM rustra_jobs WHERE queue=$1 AND state IN ('pending','running')",
        )
        .bind(&self.name)
        .fetch_one(&mut **tx)
        .await?;
        if count >= i64::from(self.capacity) {
            return Err(Error::Full);
        }
        sqlx::query("INSERT INTO rustra_jobs(queue,job_key,body,state,due_ms,max_attempts) VALUES($1,$2,$3,'pending',$4,$5)")
          .bind(&self.name).bind(key).bind(body).bind(self.now_ms()).bind(i32::from(self.retry.attempts())).execute(&mut **tx).await?;
        Ok(true)
    }
    pub async fn status(&self, key: &str) -> Result<Option<Status>, Error> {
        let row: Option<(String, i32)> =
            sqlx::query_as("SELECT state,attempts FROM rustra_jobs WHERE queue=$1 AND job_key=$2")
                .bind(&self.name)
                .bind(key)
                .fetch_optional(&self.pool)
                .await?;
        row.map(|(state, n)| {
            let state = match state.as_str() {
                "pending" => State::Pending,
                "running" => State::Running,
                "succeeded" => State::Succeeded,
                "failed" => State::Failed,
                _ => return Err(Error::Invalid),
            };
            Ok(Status {
                key: key.into(),
                state,
                attempts: n as u16,
            })
        })
        .transpose()
    }

    /// Claim in autocommit so that dropping the worker still consumes an
    /// attempt. Fence with the attempt number before starting business work.
    pub async fn run_one(&self, handler: &dyn Handler) -> Result<Option<Status>, Error> {
        let now = self.now_ms();
        let lease = now
            .checked_add(self.deadline.as_millis() as i64 + 1000)
            .ok_or(Error::Invalid)?;
        let claim:Option<(String,i32,bool)>=sqlx::query_as(
          "WITH c AS (SELECT job_key FROM rustra_jobs WHERE queue=$1 AND state IN ('pending','running')
             AND due_ms<=$2 ORDER BY due_ms,job_key LIMIT 1 FOR UPDATE SKIP LOCKED)
           UPDATE rustra_jobs j SET attempts=least(attempts+1,max_attempts),due_ms=$3,
             state=CASE WHEN attempts=max_attempts THEN 'failed' ELSE 'running' END
           FROM c WHERE j.queue=$1 AND j.job_key=c.job_key RETURNING j.job_key,j.attempts,j.state='failed'")
          .bind(&self.name).bind(now).bind(lease).fetch_optional(&self.pool).await?;
        let Some((key, n, expired)) = claim else {
            return Ok(None);
        };
        let attempts = n as u16;
        if expired {
            return Ok(Some(Status {
                key,
                attempts,
                state: State::Failed,
            }));
        }
        let mut tx = self.pool.begin().await?;
        let row: Option<(Vec<u8>, i32)> = sqlx::query_as(
            "SELECT body,max_attempts FROM rustra_jobs WHERE queue=$1 AND job_key=$2
           AND state='running' AND attempts=$3 AND due_ms>$4 FOR UPDATE",
        )
        .bind(&self.name)
        .bind(&key)
        .bind(n)
        .bind(self.now_ms())
        .fetch_optional(&mut *tx)
        .await?;
        let Some((body, max)) = row else {
            return Ok(None);
        };
        let mut work = tx.begin().await?;
        let ok = if let Ok(event) = Event::decode(&body) {
            matches!(
                timeout(
                    self.deadline,
                    handler
                        .handle(&mut work, &event, attempts)
                        .with_context(event.context())
                )
                .await,
                Ok(Ok(()))
            )
        } else {
            false
        };
        let (state, label, delay) = if ok {
            work.commit().await?;
            (State::Succeeded, "succeeded", 0)
        } else {
            work.rollback().await?;
            if n == max {
                (State::Failed, "failed", 0)
            } else {
                (
                    State::Pending,
                    "pending",
                    self.retry.delay(attempts).as_millis() as i64,
                )
            }
        };
        sqlx::query("UPDATE rustra_jobs SET state=$3,due_ms=$4 WHERE queue=$1 AND job_key=$2")
            .bind(&self.name)
            .bind(&key)
            .bind(label)
            .bind(self.now_ms().saturating_add(delay))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        tracing::info!(attempts, outcome = label, "job attempt finished");
        Ok(Some(Status {
            key,
            attempts,
            state,
        }))
    }
    /// Stop claiming on shutdown and finish the bounded attempt in flight.
    pub async fn run_until(
        &self,
        handler: &dyn Handler,
        stop: impl Future<Output = ()>,
    ) -> Result<(), Error> {
        tokio::pin!(stop);
        let mut idle = false;
        loop {
            tokio::select! {
                biased;
                _=&mut stop=>return Ok(()),
                _=async{if idle{tokio::time::sleep(Duration::from_millis(100)).await;}}=>{}
            }
            idle = self.run_one(handler).await?.is_none();
        }
    }
}
