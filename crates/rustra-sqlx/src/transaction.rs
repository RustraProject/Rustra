use crate::{DataError, Database, PgConnection};
use sqlx::Connection;
use std::time::Duration;

#[derive(Default, Debug, Clone, Copy)]
pub enum Isolation {
    #[default]
    ReadCommitted,
    RepeatableRead,
    Serializable,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub isolation: Isolation,
    pub read_only: bool,
    pub timeout: Duration,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            isolation: Isolation::ReadCommitted,
            read_only: false,
            timeout: Duration::from_secs(30),
        }
    }
}

/// A transaction is always passed explicitly. No ambient connection or task-local state.
pub struct Tx<'a> {
    db: &'a Database,
    conn: &'a mut PgConnection,
    rollback_only: bool,
}

impl Database {
    /// Bound the operation body. Acquisition and SQL statements have independent limits.
    pub async fn transaction<T>(
        &self,
        options: Options,
        work: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        let sql = match (options.isolation, options.read_only) {
            (Isolation::ReadCommitted, true) => "BEGIN ISOLATION LEVEL READ COMMITTED, READ ONLY",
            (Isolation::ReadCommitted, false) => "BEGIN ISOLATION LEVEL READ COMMITTED, READ WRITE",
            (Isolation::RepeatableRead, true) => "BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY",
            (Isolation::RepeatableRead, false) => {
                "BEGIN ISOLATION LEVEL REPEATABLE READ, READ WRITE"
            }
            (Isolation::Serializable, true) => "BEGIN ISOLATION LEVEL SERIALIZABLE, READ ONLY",
            (Isolation::Serializable, false) => "BEGIN ISOLATION LEVEL SERIALIZABLE, READ WRITE",
        };
        // Send the transaction characteristics with BEGIN. SQLx still owns
        // the transaction guard, including rollback on cancellation.
        let mut tx = self.pool().begin_with(sql).await?;
        let mut current = Tx {
            db: self,
            conn: &mut tx,
            rollback_only: false,
        };
        let result = tokio::time::timeout(options.timeout, work(&mut current))
            .await
            .unwrap_or(Err(DataError::Timeout));
        match result {
            Ok(value) if !current.rollback_only => {
                tx.commit().await.map_err(|_| DataError::Commit)?;
                Ok(value)
            }
            outcome => {
                tx.rollback().await.map_err(|_| DataError::Rollback)?;
                Err(outcome.err().unwrap_or(DataError::RollbackOnly))
            }
        }
    }
}

impl Tx<'_> {
    pub fn connection(&mut self) -> &mut PgConnection {
        self.conn
    }

    /// Prevent commit even if the caller handles the operation error.
    /// This affects the current scope, including a nested savepoint.
    pub fn mark_rollback_only(&mut self) {
        self.rollback_only = true;
    }

    /// Join the outer transaction. A failed operation poisons the whole unit of work.
    pub async fn required<T>(
        &mut self,
        work: impl AsyncFnOnce(&mut Self) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        let result = work(self).await;
        self.rollback_only |= result.is_err();
        result
    }

    /// Use a PostgreSQL savepoint. Failure rolls back just the nested unit.
    pub async fn nested<T>(
        &mut self,
        work: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        let mut tx = self.conn.begin().await?;
        let mut inner = Tx {
            db: self.db,
            conn: &mut tx,
            rollback_only: false,
        };
        match work(&mut inner).await {
            Ok(value) if !inner.rollback_only => {
                tx.commit().await.map_err(|_| DataError::Commit)?;
                Ok(value)
            }
            outcome => {
                tx.rollback().await.map_err(|_| DataError::Rollback)?;
                Err(outcome.err().unwrap_or(DataError::RollbackOnly))
            }
        }
    }

    /// Acquire a different connection. A saturated pool returns Timeout.
    pub async fn requires_new<T>(
        &mut self,
        options: Options,
        work: impl AsyncFnOnce(&mut Tx<'_>) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        self.db.transaction(options, work).await
    }
}
