use rustra::postgres::{DataError, Database, Isolation, Options, Tx};
use std::time::Duration;

type Result<T> = std::result::Result<T, DataError>;

async fn order(tx: &mut Tx<'_>, id: i64, fail: u8) -> Result<()> {
    sqlx::query("INSERT INTO orders VALUES ($1,1)")
        .bind(id)
        .execute(tx.connection())
        .await?;
    if fail == 1 {
        return Err(DataError::InvalidInput);
    }
    let change = sqlx::query("UPDATE stock SET available=available-1 WHERE id=1 AND available>0")
        .execute(tx.connection())
        .await?;
    if change.rows_affected() != 1 || fail == 2 {
        return Err(DataError::InvalidInput);
    }
    sqlx::query("INSERT INTO outbox VALUES ($1,'order.created')")
        .bind(id)
        .execute(tx.connection())
        .await?;
    if fail == 3 {
        return Err(DataError::InvalidInput);
    }
    Ok(())
}

#[rustra::transactional]
async fn annotated(tx: &mut Tx<'_>, id: i64, fail: u8) -> Result<()> {
    order(tx, id, fail).await
}

async fn snapshot(db: &Database) -> Result<(i64, i32, i64)> {
    Ok(sqlx::query_as("SELECT (SELECT count(*) FROM orders), (SELECT available FROM stock WHERE id=1), (SELECT count(*) FROM outbox)").fetch_one(db.pool()).await?)
}

async fn add(tx: &mut Tx<'_>, id: i64) -> Result<()> {
    sqlx::query("INSERT INTO stock VALUES ($1,1)")
        .bind(id)
        .execute(tx.connection())
        .await?;
    Ok(())
}

pub async fn verify(db: &Database, single: &Database) -> Result<()> {
    db.transaction(Options::default(), async |tx| add(tx, 1).await)
        .await?;
    for stage in 1..=3 {
        let explicit = db
            .transaction(Options::default(), async |tx| order(tx, 1, stage).await)
            .await;
        assert_eq!(explicit, Err(DataError::InvalidInput));
        assert_eq!(explicit, annotated(db, 1, stage).await);
        assert_eq!(snapshot(db).await?, (0, 1, 0));
    }
    let (a, b) = tokio::join!(
        annotated(db, 1, 0),
        db.transaction(Options::default(), async |tx| order(tx, 2, 0).await)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(DataError::InvalidInput)) | (Err(DataError::InvalidInput), Ok(()))
    ));
    assert_eq!(snapshot(db).await?, (1, 0, 1));
    let failure = db
        .transaction(Options::default(), async |tx| {
            sqlx::query("INSERT INTO orders VALUES (3,9999)")
                .execute(tx.connection())
                .await?;
            Ok(())
        })
        .await;
    assert_eq!(failure, Err(DataError::Commit));
    assert_eq!(snapshot(db).await?, (1, 0, 1));
    println!(
        "Passed: explicit and annotated atomic orders, failure injection, concurrent stock and deferred commit failure"
    );

    // Exercise every BEGIN variant on a single reused connection.
    for (isolation, level) in [
        (Isolation::ReadCommitted, "read committed"),
        (Isolation::RepeatableRead, "repeatable read"),
        (Isolation::Serializable, "serializable"),
    ] {
        for read_only in [true, false] {
            let options = Options {
                isolation,
                read_only,
                ..Options::default()
            };
            single.transaction(options, async |tx| {
                let actual: (String, bool) = sqlx::query_as(
                    "SELECT current_setting('transaction_isolation'), current_setting('transaction_read_only')::boolean"
                ).fetch_one(tx.connection()).await?;
                assert_eq!(actual, (level.to_owned(), read_only));
                Ok(())
            }).await?;
        }
    }

    let policy = Options {
        read_only: true,
        isolation: Isolation::Serializable,
        ..Options::default()
    };
    assert_eq!(
        db.transaction(policy, async |tx| {
            let level: String = sqlx::query_scalar("SHOW transaction_isolation")
                .fetch_one(tx.connection())
                .await?;
            assert_eq!(level, "serializable");
            add(tx, 2).await
        })
        .await,
        Err(DataError::Query)
    );

    let combined = db
        .transaction(Options::default(), async |tx| {
            tx.nested(async |inner| add(inner, 2).await).await?;
            tx.requires_new(Options::default(), async |separate| add(separate, 3).await)
                .await?;
            let failed = tx
                .required(async |shared| {
                    add(shared, 4).await?;
                    Err::<(), _>(DataError::InvalidInput)
                })
                .await;
            assert!(failed.is_err());
            Ok(())
        })
        .await;
    assert_eq!(combined, Err(DataError::RollbackOnly));
    let shortage = single
        .transaction(Options::default(), async |tx| {
            tx.requires_new(Options::default(), async |nested| add(nested, 5).await)
                .await
        })
        .await;
    assert_eq!(shortage, Err(DataError::Timeout));
    let timeout = Options {
        timeout: Duration::from_millis(100),
        ..Options::default()
    };
    let late = single
        .transaction(timeout, async |tx| {
            add(tx, 6).await?;
            std::future::pending::<Result<()>>().await
        })
        .await;
    assert_eq!(late, Err(DataError::Timeout));
    let (signal, started) = tokio::sync::oneshot::channel();
    let isolated = single.clone();
    let running = tokio::spawn(async move {
        isolated
            .transaction(Options::default(), async move |tx| {
                add(tx, 7).await?;
                signal.send(()).unwrap();
                std::future::pending::<Result<()>>().await
            })
            .await
    });
    started.await.unwrap();
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    let stocks: Vec<i64> = sqlx::query_scalar("SELECT id FROM stock ORDER BY id")
        .fetch_all(single.pool())
        .await?;
    assert_eq!(stocks, [1, 3]);
    println!(
        "Passed: isolation, read-only, savepoint, requires_new, rollback-only, saturation, deadline and cancellation"
    );
    Ok(())
}
