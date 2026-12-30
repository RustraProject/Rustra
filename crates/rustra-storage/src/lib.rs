//! Opt-in data adapters. Each adapter exposes its native client or pool.
#[cfg(feature = "mongodb")]
pub mod mongodb;
#[cfg(feature = "search")]
pub mod search;
#[cfg(any(feature = "mysql", feature = "sqlite"))]
pub use sqlx;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid storage configuration or argument")]
    Config,
    #[error("storage unavailable")]
    Unavailable,
    #[error("storage deadline exceeded")]
    Timeout,
    #[error("duplicate key or incompatible index")]
    Conflict,
    #[error("storage operation rejected")]
    Query,
    #[error("migration failed")]
    Migration,
    #[error("transaction outcome unknown")]
    Commit,
    #[error("rollback failed")]
    Rollback,
}

#[cfg(any(feature = "mysql", feature = "sqlite"))]
impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        match error {
            sqlx::Error::PoolTimedOut => Self::Timeout,
            sqlx::Error::PoolClosed | sqlx::Error::Io(_) | sqlx::Error::Tls(_) => Self::Unavailable,
            sqlx::Error::Configuration(_) => Self::Config,
            sqlx::Error::Database(e) if e.is_unique_violation() => Self::Conflict,
            _ => Self::Query,
        }
    }
}

#[cfg(any(feature = "mysql", feature = "sqlite"))]
macro_rules! sql_adapter {
    ($pool:ty, $connection:ty) => {
        #[derive(Clone)]
        pub struct Database($pool);
        impl Database {
            pub fn pool(&self) -> &$pool {
                &self.0
            }
            pub async fn ready(&self) -> Result<(), Error> {
                tokio::time::timeout(
                    Duration::from_secs(3),
                    sqlx::query("SELECT 1").execute(&self.0),
                )
                .await
                .map_err(|_| Error::Timeout)??;
                Ok(())
            }
            pub async fn migrate(&self, migrations: &sqlx::migrate::Migrator) -> Result<(), Error> {
                migrations.run(&self.0).await.map_err(|_| Error::Migration)
            }
            pub async fn transaction<T>(
                &self,
                work: impl AsyncFnOnce(&mut $connection) -> Result<T, Error>,
            ) -> Result<T, Error> {
                let mut tx = self.0.begin().await?;
                let result = tokio::time::timeout(Duration::from_secs(15), work(&mut *tx))
                    .await
                    .unwrap_or(Err(Error::Timeout));
                match result {
                    Ok(value) => {
                        tx.commit().await.map_err(|_| Error::Commit)?;
                        Ok(value)
                    }
                    Err(error) => {
                        tx.rollback().await.map_err(|_| Error::Rollback)?;
                        Err(error)
                    }
                }
            }
        }
    };
}

#[cfg(feature = "mysql")]
pub mod mysql {
    use crate::Error;
    pub use sqlx;
    use sqlx::{
        ConnectOptions, MySqlConnection, MySqlPool,
        mysql::{MySqlConnectOptions, MySqlPoolOptions},
    };
    use std::time::Duration;
    sql_adapter!(MySqlPool, MySqlConnection);
    impl Database {
        pub async fn connect(url: &str, connections: u32) -> Result<Self, Error> {
            if connections == 0 {
                return Err(Error::Config);
            }
            let options = url
                .parse::<MySqlConnectOptions>()
                .map_err(|_| Error::Config)?
                .disable_statement_logging();
            Ok(Self(
                MySqlPoolOptions::new()
                    .max_connections(connections)
                    .acquire_timeout(Duration::from_secs(3))
                    .connect_with(options)
                    .await?,
            ))
        }
    }
}

#[cfg(feature = "sqlite")]
pub mod sqlite {
    use crate::Error;
    pub use sqlx;
    use sqlx::{
        ConnectOptions, SqliteConnection, SqlitePool,
        sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    };
    use std::{path::Path, time::Duration};
    sql_adapter!(SqlitePool, SqliteConnection);
    impl Database {
        pub async fn memory() -> Result<Self, Error> {
            let options = "sqlite::memory:"
                .parse::<SqliteConnectOptions>()
                .map_err(|_| Error::Config)?;
            Self::open(options, 1).await
        }
        pub async fn file(path: impl AsRef<Path>) -> Result<Self, Error> {
            let path = path.as_ref();
            if path.as_os_str().is_empty() || path == Path::new(":memory:") {
                return Err(Error::Config);
            }
            let opts = SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .journal_mode(SqliteJournalMode::Wal);
            Self::open(opts, 4).await
        }
        async fn open(opts: SqliteConnectOptions, count: u32) -> Result<Self, Error> {
            let options = opts
                .foreign_keys(true)
                .busy_timeout(Duration::from_secs(2))
                .disable_statement_logging();
            Ok(Self(
                SqlitePoolOptions::new()
                    .max_connections(count)
                    .idle_timeout(None)
                    .max_lifetime(None)
                    .acquire_timeout(Duration::from_secs(3))
                    .connect_with(options)
                    .await?,
            ))
        }
    }
}

#[cfg(feature = "files")]
pub mod files;
