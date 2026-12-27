use crate::Result;
use rustra::{StorageError, mysql, sqlite};
use std::path::Path;

pub async fn mysql(url: &str) -> Result {
    use mysql::sqlx;
    let db = mysql::Database::connect(url, 4).await?;
    let migrations = sqlx::migrate::Migrator::new(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/mysql"
    )))
    .await?;
    db.migrate(&migrations).await?;
    db.migrate(&migrations).await?;
    db.ready().await?;
    db.transaction(async |c| {
        sqlx::query("INSERT INTO products(id,label) VALUES (?,?)")
            .bind(1_i64)
            .bind("catalog")
            .execute(c)
            .await?;
        Ok(())
    })
    .await?;
    let result = db
        .transaction(async |c| {
            sqlx::query("INSERT INTO products VALUES(2,'other')")
                .execute(&mut *c)
                .await?;
            sqlx::query("INSERT INTO products VALUES(3,'catalog')")
                .execute(c)
                .await?;
            Ok(())
        })
        .await;
    assert_eq!(result, Err(StorageError::Conflict));
    let names = sqlx::query_scalar::<_, String>("SELECT label FROM products")
        .fetch_all(db.pool())
        .await?;
    assert_eq!(names, ["catalog"]);
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let c = db.clone();
        tasks.spawn(async move { c.ready().await });
    }
    while let Some(task) = tasks.join_next().await {
        task??;
    }
    db.pool().close().await;
    assert_eq!(db.ready().await, Err(StorageError::Unavailable));
    println!(
        "MySQL migrations, InnoDB commit, rollback, bound query and concurrent pool probes passed"
    );
    Ok(())
}

pub async fn sqlite() -> Result {
    use sea_orm::{ConnectionTrait, DatabaseBackend, SqlxSqliteConnector, Statement};
    use sqlite::sqlx;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("store.sqlite");
    let db = sqlite::Database::file(&path).await?;
    let migrations = sqlx::migrate::Migrator::new(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/migrations/sqlite"
    )))
    .await?;
    db.migrate(&migrations).await?;
    db.migrate(&migrations).await?;
    db.ready().await?;
    let orm = SqlxSqliteConnector::from_sqlx_sqlite_pool(db.pool().clone());
    orm.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Sqlite,
        "INSERT INTO products(id,label) VALUES (?,?)",
        [1_i64.into(), "via-sea".into()],
    ))
    .await?;
    let first = tokio::task::spawn_blocking(move || -> Result<String> {
        use diesel::{prelude::*, sql_types::Text};
        #[derive(QueryableByName)]
        struct Product {
            #[diesel(sql_type=Text)]
            label: String,
        }
        let mut connection =
            SqliteConnection::establish(path.to_str().ok_or("Non-UTF8 SQLite path")?)?;
        let row = diesel::sql_query("SELECT label FROM products WHERE id=1")
            .get_result::<Product>(&mut connection)?;
        diesel::sql_query("INSERT INTO products(id,label) VALUES(2,?)")
            .bind::<Text, _>("via-diesel")
            .execute(&mut connection)?;
        Ok(row.label)
    })
    .await??;
    assert_eq!(first, "via-sea");
    let labels = sqlx::query_scalar::<_, String>("SELECT label FROM products ORDER BY id")
        .fetch_all(db.pool())
        .await?;
    assert_eq!(labels, ["via-sea", "via-diesel"]);
    let result = db
        .transaction(async |c| {
            sqlx::query("DELETE FROM products").execute(c).await?;
            Err::<(), _>(StorageError::Query)
        })
        .await;
    assert!(result.is_err());
    let row = orm
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Sqlite,
            "SELECT label FROM products WHERE id=2",
        ))
        .await?
        .ok_or("row missing")?;
    assert_eq!(row.try_get::<String>("", "label")?, "via-diesel");
    drop(orm);
    db.pool().close().await;
    println!("SQLite migrations, rollback and shared data through SQLx, SeaORM and Diesel passed");
    Ok(())
}

#[tokio::test]
async fn sqlite_orm_compatibility() -> Result {
    sqlite().await
}
