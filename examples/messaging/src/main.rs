//! Only run against disposable resources created by tools/messaging.py.
mod database;
mod transport;
mod workers;
use database::{Ledger, event, order};
use rustra::{
    events::{Error as WireError, Event, Retry},
    outbox::{Outcome, Store},
    postgres::{DataError, Database, sqlx},
};
use std::{env, time::Duration};
use tokio::time::{sleep, timeout};
use transport::{Port, Relay, open};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const SUB: &str = "ledger";

async fn publish(store: &Store, relay: &mut Relay<'_>) -> Result<Outcome> {
    timeout(Duration::from_secs(30), async {
        loop {
            let outcome = store.publish_one(relay).await?;
            if outcome != Outcome::Idle {
                return Ok(outcome);
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await?
}

async fn read(store: &Store, port: &mut dyn Port, ledger: &Ledger) -> Result<Outcome> {
    timeout(Duration::from_secs(35), async {
        loop {
            let outcome = store.consume_one(SUB, port, ledger).await?;
            if outcome != Outcome::Idle {
                return Ok(outcome);
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await?
}

async fn poison(store: &Store, db: &Database, port: &mut dyn Port, ledger: &Ledger) -> Result {
    let exhausted = event(0)?;
    let bad_version = Event::new("order.created", 2, "req-1", &5)?;
    let temporary = event(-2)?;
    let healthy = event(4)?;
    for bytes in [
        b"invalid JSON".to_vec(),
        exhausted.encode()?,
        bad_version.encode()?,
        temporary.encode()?,
        healthy.encode()?,
    ] {
        port.publish(&bytes).await?;
    }
    for outcome in [
        Outcome::Dead,
        Outcome::Dead,
        Outcome::Dead,
        Outcome::Applied,
        Outcome::Applied,
    ] {
        assert_eq!(read(store, port, ledger).await?, outcome);
    }
    let reasons:Vec<(String,i32)>=sqlx::query_as("SELECT reason,attempts FROM rustra_dead_letters WHERE queue='orders' AND subscriber='ledger' ORDER BY reason").fetch_all(db.pool()).await?;
    assert_eq!(
        reasons,
        [
            ("handler_exhausted".into(), 3),
            ("malformed".into(), 0),
            ("rejected".into(), 1)
        ]
    );
    let attempts: i32 = sqlx::query_scalar("SELECT attempts FROM rustra_inbox WHERE event_id=$1")
        .bind(temporary.id())
        .fetch_one(db.pool())
        .await?;
    assert_eq!(attempts, 2);
    assert_eq!(
        ledger
            .failed_calls
            .load(std::sync::atomic::Ordering::SeqCst),
        3
    );
    assert_eq!(port.ack().await, Err(WireError::Pending));
    println!(
        "Malformed, rejected and exhausted events quarantined, transient retry and healthy tail passed"
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result {
    let db = Database::connect(&env::var("RUSTRA_TEST_DATABASE_URL")?, Default::default()).await?;
    let retry = Retry::new(3, Duration::from_millis(80), Duration::from_millis(240))?;
    let store =
        Store::new(db.clone(), "orders", retry, 1)?.publish_timeout(Duration::from_secs(5))?;
    let mode = env::args().nth(1).ok_or("mode required")?;
    let mut relay = Relay {
        store: &store,
        crash: mode == "crash",
    };
    let ledger = Ledger::default();
    match mode.as_str() {
        "setup" => {
            database::prepare(&db, &store).await?;
            database::race(&db, &store).await?;
            workers::check(&db, retry).await?;
            let mut receiver = open(&store).await?;
            assert_eq!(receiver.receive().await?, None);
            assert_eq!(receiver.ack().await, Err(WireError::Pending));
        }
        "crash" => {
            store.run_until(&mut relay, std::future::pending()).await?;
            return Err("crash barrier missed".into());
        }
        "recover" => {
            assert_eq!(store.pending().await?, 1);
            let attempts: i32 =
                sqlx::query_scalar("SELECT attempts FROM rustra_outbox WHERE state='pending'")
                    .fetch_one(db.pool())
                    .await?;
            assert_eq!(attempts, 1);
            assert_eq!(publish(&store, &mut relay).await?, Outcome::Sent);
            let mut port = open(&store).await?;
            assert_eq!(read(&store, &mut *port, &ledger).await?, Outcome::Applied);
            assert_eq!(read(&store, &mut *port, &ledger).await?, Outcome::Duplicate);
            database::effects(&db, &[1]).await?;
            println!(
                "Crash between broker confirmation and SQL completion produced two deliveries and one effect"
            );
            order(&db, &store, &event(2)?, 2, false).await?;
            assert_eq!(publish(&store, &mut relay).await?, Outcome::Sent);
            let body = port.receive().await?.ok_or("missing second order")?;
            assert_eq!(port.receive().await, Err(WireError::Pending));
            assert_eq!(store.apply(SUB, &body, &ledger).await?, Outcome::Applied);
            database::effects(&db, &[1, 2]).await?;
            println!("Committed second effect, exiting without acknowledgement");
        }
        "offline" => {
            order(&db, &store, &event(3)?, 3, false).await?;
            assert_eq!(publish(&store, &mut relay).await?, Outcome::Scheduled);
            assert_eq!(store.pending().await?, 1);
            let limited = Store::new(db.clone(), "exhaust", retry, 1)?
                .publish_timeout(Duration::from_secs(1))?;
            order(&db, &limited, &event(99)?, 99, false).await?;
            let mut offline = Relay {
                store: &limited,
                crash: false,
            };
            let started = std::time::Instant::now();
            for expected in [Outcome::Scheduled, Outcome::Scheduled, Outcome::Dead] {
                assert_eq!(publish(&limited, &mut offline).await?, expected);
            }
            assert!(started.elapsed() >= Duration::from_millis(120));
            let attempts:i32=sqlx::query_scalar("SELECT attempts FROM rustra_dead_letters WHERE queue='exhaust' AND reason='publish_exhausted'").fetch_one(db.pool()).await?;
            assert_eq!(attempts, 3);
            assert_eq!(limited.pending().await?, 0);
            println!(
                "Offline publish scheduled, separate queue exhausted three attempts and released capacity"
            );
        }
        "resume" => {
            let mut port = open(&store).await?;
            assert_eq!(read(&store, &mut *port, &ledger).await?, Outcome::Duplicate);
            assert_eq!(publish(&store, &mut relay).await?, Outcome::Sent);
            assert_eq!(read(&store, &mut *port, &ledger).await?, Outcome::Applied);
            assert_eq!(store.pending().await?, 0);
            database::effects(&db, &[1, 2, 3]).await?;
            println!("Reconnection, replay after lost ack and scheduled delivery passed");
            poison(&store, &db, &mut *port, &ledger).await?;
            database::effects(&db, &[-2, 1, 2, 3, 4]).await?;
            println!("Five business effects verified without a unique constraint on the ledger");
        }
        _ => return Err("unknown mode".into()),
    }
    Ok(())
}
