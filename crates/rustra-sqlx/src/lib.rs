//! PostgreSQL adapter and connection policy.
mod transaction;
use sqlx::{
    ConnectOptions,
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::time::Duration;
pub use transaction::{Isolation, Options, Tx};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DataError {
    #[error("commit failed, check the operation outcome before retrying")]
    Commit,
    #[error("rollback failed")]
    Rollback,
    #[error("joined operation requested rollback")]
    RollbackOnly,
    #[error("invalid repository input")]
    InvalidInput,
    #[error("invalid PostgreSQL settings")]
    Configuration,
    #[error("database connection unavailable")]
    Unavailable,
    #[error("database operation timed out")]
    Timeout,
    #[error("duplicate key")]
    Conflict,
    #[error("constraint failed")]
    Constraint,
    #[error("database query failed")]
    Query,
    #[error("database migration failed")]
    Migration,
}

impl From<sqlx::Error> for DataError {
    fn from(error: sqlx::Error) -> Self {
        use sqlx::Error::*;
        match error {
            PoolTimedOut => Self::Timeout,
            PoolClosed | Io(_) | Tls(_) | WorkerCrashed | Protocol(_) => Self::Unavailable,
            Configuration(_) => Self::Configuration,
            Database(e) if e.is_unique_violation() => Self::Conflict,
            Database(e) if e.code().as_deref() == Some("57014") => Self::Timeout,
            Database(e) if e.code().is_some_and(|c| c.starts_with("23")) => Self::Constraint,
            Database(e)
                if e.code()
                    .is_some_and(|c| c.starts_with("08") || c.starts_with("57P")) =>
            {
                Self::Unavailable
            }
            _ => Self::Query,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PoolPolicy {
    pub connections: u32,
    pub acquire: Duration,
    pub statement: Duration,
}
impl Default for PoolPolicy {
    fn default() -> Self {
        Self {
            connections: 8,
            acquire: Duration::from_secs(5),
            statement: Duration::from_secs(15),
        }
    }
}

#[derive(Clone)]
pub struct Database(PgPool);

impl Database {
    pub async fn connect(url: &str, policy: PoolPolicy) -> Result<Self, DataError> {
        let ms = policy.statement.as_millis();
        if policy.connections == 0
            || policy.acquire.is_zero()
            || !(1..=i32::MAX as u128).contains(&ms)
        {
            return Err(DataError::Configuration);
        }
        let options = url
            .parse::<PgConnectOptions>()
            .map_err(|_| DataError::Configuration)?
            .disable_statement_logging()
            .options([("statement_timeout", ms.to_string())]);
        let pool = PgPoolOptions::new()
            .max_connections(policy.connections)
            .acquire_timeout(policy.acquire)
            .connect_with(options)
            .await?;
        Ok(Self(pool))
    }

    pub fn pool(&self) -> &PgPool {
        &self.0
    }

    pub async fn migrate(&self, migrations: &Migrator) -> Result<(), DataError> {
        migrations
            .run(&self.0)
            .await
            .map_err(|_| DataError::Migration)
    }

    pub async fn ready(&self) -> Result<(), DataError> {
        sqlx::query("SELECT 1").execute(&self.0).await?;
        Ok(())
    }
}
pub use sqlx::{self, PgConnection, PgPool, Postgres};
