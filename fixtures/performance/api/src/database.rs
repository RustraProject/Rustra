//! Equivalent SQL, including the isolation command and the failure after outbox insertion.
use axum::{
    Router,
    extract::{Path, State},
    http::StatusCode as Code,
    routing::{get, post},
};
use sqlx::PgPool;

mod workload;
use workload::change;

#[cfg(feature = "framework")]
type Store = rustra::postgres::Database;
#[cfg(not(feature = "framework"))]
type Store = PgPool;

pub async fn routes(url: &str) -> Result<Router, Box<dyn std::error::Error>> {
    #[cfg(feature = "framework")]
    let db = Store::connect(url, Default::default()).await?;
    #[cfg(not(feature = "framework"))]
    let db = {
        use sqlx::{
            ConnectOptions,
            postgres::{PgConnectOptions, PgPoolOptions},
        };
        let options = url
            .parse::<PgConnectOptions>()?
            .disable_statement_logging()
            .options([("statement_timeout", "15000")]);
        PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(std::time::Duration::from_secs(5))
            .connect_with(options)
            .await?
    };
    #[cfg(feature = "framework")]
    let pool = db.pool().clone();
    #[cfg(not(feature = "framework"))]
    let pool = db.clone();
    Ok(Router::new()
        .route("/read", get(read))
        .route("/write", post(write))
        .with_state(pool)
        .merge(
            Router::new()
                .route("/tx/{decision}", post(order))
                .with_state(db),
        ))
}

async fn read(State(db): State<PgPool>) -> Result<String, Code> {
    sqlx::query_scalar("SELECT name FROM inventory WHERE id=$1")
        .bind(1_i32)
        .fetch_one(&db)
        .await
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)
}

async fn write(State(db): State<PgPool>) -> Result<Code, Code> {
    sqlx::query("INSERT INTO notes(body) VALUES ($1)")
        .bind("hello")
        .execute(&db)
        .await
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    Ok(Code::CREATED)
}

#[cfg(feature = "framework")]
async fn transaction(db: Store, commit: bool) -> Result<(), Code> {
    use rustra::postgres::DataError;
    let result = db
        .transaction(Default::default(), async move |tx| {
            change(tx.connection()).await?;
            if commit {
                Ok(())
            } else {
                Err(DataError::InvalidInput)
            }
        })
        .await;
    match result {
        Ok(()) if commit => Ok(()),
        Err(DataError::InvalidInput) if !commit => Ok(()),
        _ => Err(Code::INTERNAL_SERVER_ERROR),
    }
}
#[cfg(not(feature = "framework"))]
async fn transaction(db: Store, commit: bool) -> Result<(), Code> {
    let fail = |_| Code::INTERNAL_SERVER_ERROR;
    let mut tx = db
        .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED, READ WRITE")
        .await
        .map_err(fail)?;
    tokio::time::timeout(std::time::Duration::from_secs(30), change(&mut tx))
        .await
        .map_err(|_| Code::GATEWAY_TIMEOUT)?
        .map_err(fail)?;
    if commit {
        tx.commit().await
    } else {
        tx.rollback().await
    }
    .map_err(fail)
}

async fn order(
    State(db): State<Store>,
    Path(decision): Path<String>,
) -> Result<&'static str, Code> {
    let commit = match decision.as_str() {
        "commit" => true,
        "rollback" => false,
        _ => return Err(Code::BAD_REQUEST),
    };
    transaction(db, commit).await?;
    Ok(if commit { "committed" } else { "rolled_back" })
}
