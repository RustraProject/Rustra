use super::{Error, Outcome, Store};
use rustra_events::{Consumer, Error as Transport, Event, FutureExt, async_trait, valid_name};
use rustra_sqlx::{
    DataError, PgConnection,
    sqlx::{self, Acquire},
};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Retry,
    Reject,
}

impl From<sqlx::Error> for Failure {
    fn from(_: sqlx::Error) -> Self {
        Self::Retry
    }
}

/// All durable effects belong on the supplied connection. Returning a failure
/// rolls the handler back to a savepoint before recording its attempt.
#[async_trait]
pub trait Handler: Send + Sync {
    async fn handle(&self, conn: &mut PgConnection, event: &Event) -> Result<(), Failure>;
}

impl Store {
    /// Pull one message. Cancellation or an error before ack requires reopening the receiver.
    pub async fn consume_one(
        &self,
        subscriber: &str,
        consumer: &mut (impl Consumer + ?Sized),
        handler: &dyn Handler,
    ) -> Result<Outcome, Error> {
        if !valid_name(subscriber) {
            return Err(Transport::Invalid.into());
        }
        let Some(body) = timeout(Duration::from_secs(12), consumer.receive())
            .await
            .map_err(|_| Transport::Unavailable)??
        else {
            return Ok(Outcome::Idle);
        };
        let outcome = self.apply(subscriber, &body, handler).await?;
        timeout(Duration::from_secs(8), consumer.ack())
            .await
            .map_err(|_| Transport::Unavailable)??;
        Ok(outcome)
    }

    /// May also be called by a native receiver. Acknowledge only on success.
    pub async fn apply(
        &self,
        subscriber: &str,
        body: &[u8],
        handler: &dyn Handler,
    ) -> Result<Outcome, Error> {
        if !valid_name(subscriber) {
            return Err(Transport::Invalid.into());
        }
        let Ok(event) = Event::decode(body) else {
            let mut tx = self.db.pool().begin().await?;
            self.dead(&mut tx, subscriber, "", body, 0, "malformed")
                .await?;
            tx.commit().await.map_err(|_| DataError::Commit)?;
            return Ok(Outcome::Dead);
        };
        let digest = Sha256::digest(body).to_vec();
        // A row lock serializes competing deliveries. Release it before backoff.
        for _ in 0..=self.retry.attempts() {
            let mut tx = self.db.pool().begin().await?;
            sqlx::query(
                "INSERT INTO rustra_inbox(queue,subscriber,event_id,fingerprint)
                VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            )
            .bind(&self.queue)
            .bind(subscriber)
            .bind(event.id())
            .bind(&digest)
            .execute(&mut *tx)
            .await?;
            let (prior,state,attempts,wait):(Vec<u8>,String,i32,f64)=sqlx::query_as(
                "SELECT fingerprint,state,attempts,extract(epoch FROM due-clock_timestamp())::float8
                 FROM rustra_inbox WHERE queue=$1 AND subscriber=$2 AND event_id=$3 FOR UPDATE")
                .bind(&self.queue).bind(subscriber).bind(event.id()).fetch_one(&mut *tx).await?;
            if prior != digest {
                self.dead(&mut tx, subscriber, event.id(), body, 0, "id_conflict")
                    .await?;
                tx.commit().await.map_err(|_| DataError::Commit)?;
                return Ok(Outcome::Dead);
            }
            if state != "pending" {
                tx.rollback().await?;
                return Ok(Outcome::Duplicate);
            }
            if wait > 0.0 {
                tx.rollback().await?;
                sleep(Duration::from_secs_f64(wait.min(60.0))).await;
                continue;
            }
            let mut savepoint = tx.begin().await?;
            let result = timeout(
                Duration::from_secs(10),
                handler
                    .handle(&mut savepoint, &event)
                    .with_context(event.context()),
            )
            .await
            .unwrap_or(Err(Failure::Retry));
            let attempt = attempts + 1;
            let (next, reason, delay) = match result {
                Ok(()) => {
                    savepoint.commit().await?;
                    ("applied", "", 0.0)
                }
                Err(failure) => {
                    savepoint.rollback().await?;
                    match failure {
                        Failure::Reject => ("dead", "rejected", 0.0),
                        Failure::Retry if attempt >= i32::from(self.retry.attempts()) => {
                            ("dead", "handler_exhausted", 0.0)
                        }
                        Failure::Retry => (
                            "pending",
                            "",
                            self.retry.delay(attempt as u16).as_secs_f64(),
                        ),
                    }
                }
            };
            sqlx::query(
                "UPDATE rustra_inbox SET state=$4,attempts=$5,
                  due=clock_timestamp()+$6*interval '1 second'
                  WHERE queue=$1 AND subscriber=$2 AND event_id=$3",
            )
            .bind(&self.queue)
            .bind(subscriber)
            .bind(event.id())
            .bind(next)
            .bind(attempt)
            .bind(delay)
            .execute(&mut *tx)
            .await?;
            if next == "dead" {
                self.dead(&mut tx, subscriber, event.id(), body, attempt, reason)
                    .await?;
            }
            tx.commit().await.map_err(|_| DataError::Commit)?;
            if next != "pending" {
                return Ok(if next == "dead" {
                    Outcome::Dead
                } else {
                    Outcome::Applied
                });
            }
            sleep(Duration::from_secs_f64(delay)).await;
        }
        Err(DataError::Timeout.into())
    }
}
