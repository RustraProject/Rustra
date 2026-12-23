use crate::Result;
use rustra::{
    cache::{Cache, Error, Outage},
    postgres::{DataError, Database, sqlx},
};
use std::{
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

const TTL: Duration = Duration::from_secs(60);

async fn update(
    cache: &Cache,
    db: &Database,
    rollback: bool,
) -> Result<std::result::Result<(), Error>> {
    let result = cache
        .transaction("row", db, Default::default(), async |tx| {
            sqlx::query("UPDATE records SET label='new'")
                .execute(tx.connection())
                .await?;
            if rollback {
                return Err(DataError::InvalidInput);
            }
            Ok(())
        })
        .await;
    if rollback {
        assert!(matches!(result, Err(DataError::InvalidInput)));
        let name = sqlx::query_scalar::<_, String>("SELECT label FROM records")
            .fetch_one(db.pool())
            .await?;
        assert_eq!(name, "old");
        assert_eq!(cache.get("row").await?, Some(b"old".to_vec()));
        return Ok(Ok(()));
    }
    let status = result?.invalidation;
    let name = sqlx::query_scalar::<_, String>("SELECT label FROM records")
        .fetch_one(db.pool())
        .await?;
    assert_eq!(name, "new");
    Ok(status)
}

async fn signal(action: &'static str) -> Result {
    println!("{action}");
    std::io::stdout().flush()?;
    let ack = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map(|_| line)
    })
    .await??;
    assert_eq!(ack.trim(), "ok");
    Ok(())
}

pub async fn run(url: &str) -> Result {
    let cache = Cache::redis("shop", url, Outage::Strict)?;
    let other = Cache::redis("other", url, Outage::Strict)?;
    let bypass = Cache::redis("shop", url, Outage::Bypass)?;
    cache.ready().await?;
    assert!(cache.client().is_some());
    assert_eq!(cache.get("short").await?, None);
    cache
        .put("short", b"data", Duration::from_millis(800))
        .await?;
    assert_eq!(cache.get("short").await?, Some(b"data".to_vec()));
    assert_eq!(other.get("short").await?, None);
    tokio::time::timeout(Duration::from_secs(4), async {
        while cache.get("short").await?.is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok::<(), Error>(())
    })
    .await??;
    let count = Arc::new(AtomicUsize::new(0));
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..32 {
        let c = cache.clone();
        let loads = count.clone();
        tasks.spawn(async move {
            c.get_or_load("hot", TTL, || async move {
                loads.fetch_add(1, Ordering::Relaxed);
                tokio::task::yield_now().await;
                Ok(b"hit".to_vec())
            })
            .await
        });
    }
    while let Some(out) = tasks.join_next().await {
        assert_eq!(out??, b"hit");
    }
    assert_eq!(count.load(Ordering::Relaxed), 1);
    let read = cache
        .get_or_load("race", TTL, || async {
            bypass.invalidate("race").await?;
            Ok(b"stale".to_vec())
        })
        .await?;
    assert_eq!(read, b"stale");
    assert_eq!(cache.get("race").await?, None);
    let db = Database::connect(
        &std::env::var("RUSTRA_TEST_DATABASE_URL")?,
        Default::default(),
    )
    .await?;
    sqlx::query("CREATE TABLE records (label text)")
        .execute(db.pool())
        .await?;
    for c in [Cache::local("catalog", 8)?, cache.clone()] {
        sqlx::query("DELETE FROM records")
            .execute(db.pool())
            .await?;
        sqlx::query("INSERT INTO records VALUES('old')")
            .execute(db.pool())
            .await?;
        c.put("row", b"old", TTL).await?;
        update(&c, &db, true).await??;
        update(&c, &db, false).await??;
        assert!(c.get("row").await?.is_none());
    }
    println!(
        "Redis miss, hit, TTL, namespaces, 32 callers, cross-handle invalidation and PostgreSQL commit/rollback passed"
    );
    sqlx::query("UPDATE records SET label='old'")
        .execute(db.pool())
        .await?;
    bypass.put("row", b"old", TTL).await?;
    signal("pause").await?;
    assert!(cache.ready().await.is_err());
    let failure = update(&bypass, &db, false).await?;
    assert!(failure.is_err());
    assert!(
        cache
            .get_or_load("row", TTL, || async { panic!("strict mode must fail") })
            .await
            .is_err()
    );
    assert_eq!(
        bypass
            .get_or_load("row", TTL, || async { Ok(b"fallback".to_vec()) })
            .await?,
        b"fallback"
    );
    signal("resume").await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while cache.ready().await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    assert!(bypass.get("row").await?.is_none());
    bypass.put("row", b"new", TTL).await?;
    assert_eq!(cache.get("row").await?, Some(b"new".to_vec()));
    println!(
        "Redis outage, bypass and strict behavior, post-commit failure, reconnect and repair passed"
    );
    Ok(())
}
