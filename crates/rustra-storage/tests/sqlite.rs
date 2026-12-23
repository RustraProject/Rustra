#![cfg(feature = "sqlite")]
use rustra_storage::{Error, sqlite::Database, sqlx};

#[tokio::test]
async fn memory_pool_and_transaction_are_consistent() -> Result<(), Error> {
    let db = Database::memory().await?;
    sqlx::query("CREATE TABLE entry(id INTEGER PRIMARY KEY, label TEXT UNIQUE)")
        .execute(db.pool())
        .await?;
    db.transaction(async |conn| {
        sqlx::query("INSERT INTO entry VALUES(?,?)")
            .bind(1)
            .bind("first")
            .execute(conn)
            .await?;
        Ok(())
    })
    .await?;
    let result = db
        .transaction(async |conn| {
            sqlx::query("INSERT INTO entry VALUES(2,'second')")
                .execute(&mut *conn)
                .await?;
            sqlx::query("INSERT INTO entry VALUES(3,'first')")
                .execute(conn)
                .await?;
            Ok(())
        })
        .await;
    assert_eq!(result, Err(Error::Conflict));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM entry")
            .fetch_one(db.pool())
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA foreign_keys")
            .fetch_one(db.pool())
            .await?,
        1
    );
    db.pool().close().await;
    assert_eq!(db.ready().await, Err(Error::Unavailable));
    Ok(())
}
