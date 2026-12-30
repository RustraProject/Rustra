use super::Result;
use async_trait::async_trait;
use rustra::{
    batch::{Batch, Chunk, Progress},
    events::{Event, Retry},
    jobs::{Error, Handler, Queue, State},
    postgres::{DataError, Database, PgConnection, sqlx},
    scheduler::{Schedule, Scheduler, Tick},
};
use std::{ops::Range, sync::Arc, time::Duration};
use tokio::sync::Notify;

const SECOND: Duration = Duration::from_secs(1);
#[derive(Default, Clone)]
struct Clock(rustra_test::ManualClock);
impl Clock {
    fn advance(&self, ms: u64) {
        self.0.advance(ms);
    }
    fn queue(&self, db: &Database, name: &str, capacity: u32) -> Result<Queue> {
        let clock = self.clone();
        let retry = Retry::new(3, Duration::from_millis(100), SECOND)?;
        Ok(
            Queue::new(db.pool().clone(), name, retry, capacity, SECOND)?
                .with_clock(move || clock.0.now_ms()),
        )
    }
}
struct Ledger;
#[async_trait]
impl Handler for Ledger {
    async fn handle(
        &self,
        conn: &mut PgConnection,
        event: &Event,
        attempt: u16,
    ) -> Result<(), DataError> {
        let label = event.correlation();
        sqlx::query("INSERT INTO effects VALUES($1)")
            .bind(label)
            .execute(conn)
            .await?;
        match label {
            "crash" if attempt == 1 => std::process::exit(73),
            "temporary" if attempt == 1 => Err(DataError::Unavailable),
            "permanent" => Err(DataError::Constraint),
            _ => Ok(()),
        }
    }
}
fn job(name: &str) -> Result<Event> {
    Ok(Event::new("example.job", 1, name, &name)?)
}
async fn count(db: &Database, label: &str) -> Result<i64> {
    Ok(
        sqlx::query_scalar("SELECT count(*) FROM effects WHERE label=$1")
            .bind(label)
            .fetch_one(db.pool())
            .await?,
    )
}

async fn scheduled(db: &Database) -> Result {
    let clock = Clock::default();
    let queue = clock.queue(db, "timer", 1)?;
    let a = Scheduler::register(queue.clone(), "hourly", Schedule::every(SECOND)?).await?;
    let b = Scheduler::register(queue.clone(), "hourly", Schedule::every(SECOND)?).await?;
    assert!(
        Scheduler::register(queue.clone(), "hourly", Schedule::every(SECOND * 2)?)
            .await
            .is_err()
    );
    assert_eq!(a.tick().await?, Tick::Idle);
    clock.advance(1000);
    let (left, right) = tokio::join!(a.tick(), b.tick());
    assert!(matches!(
        (left?, right?),
        (Tick::Idle, Tick::Queued(_)) | (Tick::Queued(_), Tick::Idle)
    ));
    clock.advance(4500);
    assert_eq!(a.tick().await?, Tick::Skipped);
    assert_eq!(
        queue.enqueue("overflow", &job("full")?).await,
        Err(Error::Full)
    );
    let (left, right) = tokio::join!(queue.run_one(&Ledger), queue.run_one(&Ledger));
    assert_ne!(left?.is_some(), right?.is_some());
    clock.advance(499);
    assert_eq!(b.tick().await?, Tick::Idle);
    clock.advance(1);
    assert!(matches!(a.tick().await?, Tick::Queued(_)));
    assert_eq!(b.tick().await?, Tick::Idle);
    queue.run_one(&Ledger).await?;
    assert_eq!(count(db, "hourly").await?, 2);
    println!("two schedulers and workers, coalescing, no overlap, queue bound passed");
    Ok(())
}

struct Import {
    fail: bool,
    block: Option<Arc<Notify>>,
}
#[async_trait]
impl Chunk for Import {
    async fn apply(&self, conn: &mut PgConnection, range: Range<i64>) -> Result<(), DataError> {
        for n in range {
            sqlx::query("INSERT INTO imported VALUES($1)")
                .bind(n)
                .execute(&mut *conn)
                .await?;
            if self.fail {
                return Err(DataError::Constraint);
            }
            if let Some(signal) = &self.block {
                signal.notify_one();
                std::future::pending::<()>().await;
            }
        }
        Ok(())
    }
}
const IMPORT: Import = Import {
    fail: false,
    block: None,
};
async fn batch(db: &Database) -> Result<Batch> {
    Ok(Batch::open(db.pool().clone(), "input.v1", 5, 2, SECOND * 5).await?)
}

pub async fn start(db: &Database) -> Result {
    scheduled(db).await?;
    let work = batch(db).await?;
    assert_eq!(work.step(&IMPORT).await?, Progress::Advanced(2));
    assert_eq!(
        work.step(&Import {
            fail: true,
            block: None
        })
        .await,
        Err(DataError::Constraint)
    );
    let signal = Arc::new(Notify::new());
    let blocked = Import {
        fail: false,
        block: Some(signal.clone()),
    };
    {
        // Keep the first transaction alive while the other worker probes the lock.
        let in_flight = work.step(&blocked);
        tokio::pin!(in_flight);
        tokio::select! {
            result = &mut in_flight => panic!("unexpected batch outcome {result:?}"),
            _ = signal.notified() => assert_eq!(work.step(&IMPORT).await?, Progress::Busy),
        }
    }
    assert_eq!(work.checkpoint().await?, 2);
    let clock = Clock::default();
    let queue = clock.queue(db, "ledger", 2)?;
    for (name, expected) in [("success", 1), ("temporary", 2), ("permanent", 3)] {
        let event = job(name)?;
        assert!(queue.enqueue(name, &event).await?);
        for n in 1..=expected {
            let outcome = queue.run_one(&Ledger).await?.unwrap();
            assert_eq!(outcome.attempts, n);
            if n < expected {
                assert_eq!(outcome.state, State::Pending);
                assert!(queue.run_one(&Ledger).await?.is_none());
                assert_eq!(count(db, name).await?, 0);
                clock.advance(1000);
            }
        }
    }
    assert_eq!(
        queue.enqueue("success", &job("different")?).await,
        Err(Error::Conflict)
    );
    queue.enqueue("crash", &job("crash")?).await?;
    queue.run_one(&Ledger).await?;
    Ok(())
}

pub async fn resume(db: &Database) -> Result {
    let clock = Clock::default();
    clock.advance(3000);
    let queue = clock.queue(db, "ledger", 2)?;
    assert_eq!(count(db, "crash").await?, 0);
    assert_eq!(queue.status("crash").await?.unwrap().state, State::Running);
    assert!(queue.run_one(&Ledger).await?.is_none());
    clock.advance(2000);
    queue.run_one(&Ledger).await?;
    for (key, n, state, effects) in [
        ("success", 1, State::Succeeded, 1),
        ("temporary", 2, State::Succeeded, 1),
        ("permanent", 3, State::Failed, 0),
        ("crash", 2, State::Succeeded, 1),
    ] {
        assert!(!queue.enqueue(key, &job(key)?).await?);
        let status = queue.status(key).await?.unwrap();
        assert_eq!((status.attempts, status.state), (n, state));
        assert_eq!(count(db, key).await?, effects);
        println!("after restart {key} {state:?} attempts={n} effects={effects}");
    }
    assert!(queue.run_one(&Ledger).await?.is_none());
    let work = batch(db).await?;
    assert_eq!(work.checkpoint().await?, 2);
    assert_eq!(work.step(&IMPORT).await?, Progress::Advanced(4));
    assert_eq!(work.step(&IMPORT).await?, Progress::Advanced(5));
    assert_eq!(work.step(&IMPORT).await?, Progress::Complete);
    let values: Vec<i64> = sqlx::query_scalar("SELECT position FROM imported ORDER BY position")
        .fetch_all(db.pool())
        .await?;
    assert_eq!(values, vec![0, 1, 2, 3, 4]);
    println!("batch rollback, worker contention and restart from 2 through 5 passed");
    Ok(())
}
