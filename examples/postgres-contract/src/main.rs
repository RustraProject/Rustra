//! Disposable PostgreSQL contract runner.
mod repository;
mod transactions;
mod users;
use rustra::postgres::{DataError, Database, PoolPolicy};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("RUSTRA_TEST_DATABASE_URL")?;
    if !url.contains("@127.0.0.1:") || !url.ends_with("/rustra") {
        return Err("Use tools/postgres.py".into());
    }
    let db = Database::connect(&url, Default::default()).await?;
    let present: bool = sqlx::query_scalar("SELECT to_regclass('public.users') IS NOT NULL")
        .fetch_one(db.pool())
        .await
        .map_err(DataError::from)?;
    assert!(!present, "expected a fresh disposable schema");
    db.migrate(&sqlx::migrate!()).await?;
    db.migrate(&sqlx::migrate!()).await?;
    assert_eq!(users::by_id(&db, 1).await?, None);
    let name = "O'Neil";
    let email = "same@example.test";
    let (a, b) = tokio::join!(
        users::insert(&db, email, name),
        users::insert(&db, email, name)
    );
    let row = match (a, b) {
        (Ok(row), Err(DataError::Conflict)) | (Err(DataError::Conflict), Ok(row)) => row,
        _ => return Err("expected exactly one successful insert and one conflict".into()),
    };
    assert_eq!(row.name, name);
    assert_eq!(users::by_id(&db, row.id).await?, Some(row));
    assert_eq!(
        users::insert(&db, "invalid@example.test", " ").await,
        Err(DataError::Constraint)
    );
    println!(
        "Passed: fresh schema, migration replay, absence, typed reads, bound inserts, unique race and check constraint"
    );
    let limited = Database::connect(
        &url,
        PoolPolicy {
            connections: 1,
            acquire: Duration::from_secs(1),
            ..Default::default()
        },
    )
    .await?;
    let lease = limited.pool().acquire().await.map_err(DataError::from)?;
    assert_eq!(limited.ready().await, Err(DataError::Timeout));
    drop(lease);
    limited.ready().await?;
    transactions::verify(&db, &limited).await?;
    repository::verify(&db).await?;
    limited.pool().close().await;
    db.pool().close().await;
    assert_eq!(users::by_id(&db, 1).await, Err(DataError::Unavailable));
    println!("Passed: acquire deadline, recovered lease and unavailable pool");
    Ok(())
}
