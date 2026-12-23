//! Force overlapping leases at a controlled boundary on a dedicated test queue.
use super::{
    Database, Duration, Outcome, Result, Retry, Store,
    database::{event, order},
};
use rustra::{
    events::{Error, Publisher, async_trait},
    outbox::Error as StoreError,
    postgres::sqlx,
};
use tokio::sync::oneshot;

struct Barrier {
    started: Option<oneshot::Sender<()>>,
    finish: Option<oneshot::Receiver<()>>,
}

#[async_trait]
impl Publisher for Barrier {
    async fn publish(&mut self, _: &[u8]) -> std::result::Result<(), Error> {
        if let Some(tx) = self.started.take() {
            tx.send(()).map_err(|_| Error::Unavailable)?
        }
        if let Some(rx) = self.finish.take() {
            rx.await.map_err(|_| Error::Unavailable)?
        }
        Ok(())
    }
}

pub async fn check(db: &Database, retry: Retry) -> Result {
    let queue = Store::new(db.clone(), "race", retry, 2)?;
    order(db, &queue, &event(70)?, 70, false).await?;
    let (begin, started) = oneshot::channel();
    let (end, finish) = oneshot::channel();
    let mut slow = Barrier {
        started: Some(begin),
        finish: Some(finish),
    };
    let mut fast = Barrier {
        started: None,
        finish: None,
    };
    let prior = queue.publish_one(&mut slow);
    tokio::pin!(prior);
    tokio::select! {
        result=&mut prior=>panic!("early publication: {result:?}"),
        result=started=>result?,
    }
    assert_eq!(queue.publish_one(&mut fast).await?, Outcome::Idle);
    // Expire only this test lease to model a paused worker without a timing race.
    sqlx::query("UPDATE rustra_outbox SET due=clock_timestamp() WHERE queue='race'")
        .execute(db.pool())
        .await?;
    assert_eq!(queue.publish_one(&mut fast).await?, Outcome::Sent);
    end.send(()).unwrap();
    assert!(matches!(prior.await, Err(StoreError::Superseded)));
    assert_eq!(queue.pending().await?, 0);

    order(db, &queue, &event(71)?, 71, false).await?;
    order(db, &queue, &event(72)?, 72, false).await?;
    let (stop, stopped) = oneshot::channel();
    let mut draining = Barrier {
        started: Some(stop),
        finish: None,
    };
    tokio::time::timeout(
        Duration::from_secs(8),
        queue.run_until(&mut draining, async { stopped.await.unwrap() }),
    )
    .await??;
    assert_eq!(queue.pending().await?, 1);
    assert_eq!(queue.publish_one(&mut fast).await?, Outcome::Sent);
    assert_eq!(queue.pending().await?, 0);
    println!("Exclusive lease, stale completion fence and drain before next claim passed");
    Ok(())
}
