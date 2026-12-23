use rustra_cache::{Cache, Error};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

#[tokio::test(start_paused = true)]
async fn expiration_limits_and_explicit_eviction() -> Result<(), Error> {
    let cache = Cache::local("catalog", 2)?;
    assert!(matches!(Cache::local("", 1), Err(Error::Config)));
    assert!(matches!(Cache::local("items", 0), Err(Error::Config)));
    assert_eq!(
        cache.put("a", b"old", Duration::ZERO).await,
        Err(Error::Config)
    );
    let ttl = Duration::from_secs(2);
    assert_eq!(cache.get("a").await?, None);
    cache.put("a", b"one", ttl).await?;
    assert_eq!(cache.get("a").await?, Some(b"one".to_vec()));
    tokio::time::advance(ttl).await;
    assert_eq!(cache.get("a").await?, None);
    cache.put("a", b"one", ttl).await?;
    cache.put("b", b"two", ttl).await?;
    cache.put("c", b"three", ttl).await?;
    assert!(cache.get("a").await?.is_none() || cache.get("b").await?.is_none());
    cache.invalidate("c").await?;
    assert!(cache.get("c").await?.is_none());
    Ok(())
}

#[tokio::test]
async fn one_loader_and_no_poison_after_failure() -> Result<(), Error> {
    let cache = Cache::local("catalog", 8)?;
    let calls = Arc::new(AtomicUsize::new(0));
    let ttl = Duration::from_secs(30);
    assert_eq!(
        cache
            .get_or_load("a", ttl, || async { Err(Error::Load) })
            .await,
        Err(Error::Load)
    );
    let mut group = tokio::task::JoinSet::new();
    for _ in 0..48 {
        let c = cache.clone();
        let count = calls.clone();
        group.spawn(async move {
            c.get_or_load("a", ttl, || async move {
                count.fetch_add(1, Ordering::Relaxed);
                tokio::task::yield_now().await;
                Ok(b"done".to_vec())
            })
            .await
        });
    }
    while let Some(task) = group.join_next().await {
        assert_eq!(task.unwrap()?, b"done");
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    Ok(())
}

#[tokio::test]
async fn invalidation_waits_for_an_inflight_fill() -> Result<(), Error> {
    let cache = Cache::local("catalog", 8)?;
    let (started, waiting) = tokio::sync::oneshot::channel();
    let (release, done) = tokio::sync::oneshot::channel();
    let reader = cache.clone();
    let read = tokio::spawn(async move {
        reader
            .get_or_load("a", Duration::from_secs(30), || async move {
                started.send(()).unwrap();
                done.await.unwrap();
                Ok(b"old".to_vec())
            })
            .await
    });
    waiting.await.unwrap();
    let writer = cache.clone();
    let invalidate = tokio::spawn(async move { writer.invalidate("a").await });
    release.send(()).unwrap();
    assert_eq!(read.await.unwrap()?, b"old");
    invalidate.await.unwrap()?;
    assert!(cache.get("a").await?.is_none());
    Ok(())
}
