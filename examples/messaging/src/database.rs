use super::{DataError, Database, Event, Outcome, Result, Store, sqlx};
use rustra::{
    events::{
        async_trait,
        opentelemetry::{
            Context,
            trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState},
        },
    },
    outbox::{Failure, Handler},
    postgres::PgConnection,
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn event(id: i64) -> Result<Event> {
    let parent = SpanContext::new(
        TraceId::from(42u128),
        SpanId::from(7u64),
        TraceFlags::SAMPLED,
        true,
        TraceState::default(),
    );
    let _guard = Context::new().with_remote_span_context(parent).attach();
    Ok(Event::new("order.created", 1, "request-1", &id)?)
}

pub async fn order(
    db: &Database,
    store: &Store,
    event: &Event,
    id: i64,
    fail: bool,
) -> std::result::Result<(), DataError> {
    db.transaction(Default::default(), async |tx| {
        sqlx::query("INSERT INTO orders VALUES ($1)")
            .bind(id)
            .execute(tx.connection())
            .await?;
        store.enqueue(tx, event).await?;
        if fail {
            return Err(DataError::InvalidInput);
        }
        Ok(())
    })
    .await
}

pub async fn prepare(db: &Database, store: &Store) -> Result {
    store.install().await?;
    store.install().await?;
    sqlx::raw_sql(
        "CREATE TABLE orders (id BIGINT PRIMARY KEY); CREATE TABLE effects (id BIGINT NOT NULL);",
    )
    .execute(db.pool())
    .await?;
    let first = event(1)?;
    assert_eq!(
        order(db, store, &first, 1, true).await,
        Err(DataError::InvalidInput)
    );
    assert_eq!(store.pending().await?, 0);
    order(db, store, &first, 1, false).await?;
    assert_eq!(
        order(db, store, &event(2)?, 2, false).await,
        Err(DataError::Constraint)
    );
    assert_eq!(store.pending().await?, 1);
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM orders")
        .fetch_all(db.pool())
        .await?;
    assert_eq!(ids, [1]);
    println!("Atomic order rollback and bounded outbox passed");
    Ok(())
}

#[derive(Default)]
pub struct Ledger {
    pub failed_calls: AtomicUsize,
    transient: AtomicUsize,
}

#[async_trait]
impl Handler for Ledger {
    async fn handle(
        &self,
        conn: &mut PgConnection,
        event: &Event,
    ) -> std::result::Result<(), Failure> {
        let id: i64 = event
            .read("order.created", 1)
            .map_err(|_| Failure::Reject)?;
        assert_eq!(event.correlation(), "request-1");
        assert_eq!(
            Context::current().span().span_context().trace_id(),
            TraceId::from(42u128)
        );
        sqlx::query("INSERT INTO effects VALUES($1)")
            .bind(id)
            .execute(conn)
            .await?;
        match id {
            0 => {
                self.failed_calls.fetch_add(1, Ordering::SeqCst);
                Err(Failure::Retry)
            }
            -2 if self.transient.fetch_add(1, Ordering::SeqCst) == 0 => Err(Failure::Retry),
            _ => Ok(()),
        }
    }
}

pub async fn effects(db: &Database, ids: &[i64]) -> Result {
    let observed: Vec<i64> = sqlx::query_scalar("SELECT id FROM effects ORDER BY id")
        .fetch_all(db.pool())
        .await?;
    assert_eq!(observed, ids);
    Ok(())
}

pub async fn race(db: &Database, store: &Store) -> Result {
    let body = event(80)?.encode()?;
    let ledger = Ledger::default();
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let copy = store.clone();
        let data = body.clone();
        tasks.spawn(async move { copy.apply("race", &data, &Ledger::default()).await });
    }
    let mut hits = 0;
    while let Some(task) = tasks.join_next().await {
        match task?? {
            Outcome::Applied => hits += 1,
            Outcome::Duplicate => (),
            other => panic!("unexpected delivery {other:?}"),
        }
    }
    assert_eq!(hits, 1);
    effects(db, &[80]).await?;
    let forged = String::from_utf8(body)?.replace("\"payload\":80", "\"payload\":81");
    assert_eq!(
        store.apply("race", forged.as_bytes(), &ledger).await?,
        Outcome::Dead
    );
    effects(db, &[80]).await?;
    sqlx::query("DELETE FROM effects WHERE id=80")
        .execute(db.pool())
        .await?;
    println!("Twelve racing receipts, altered duplicate and W3C propagation passed");
    Ok(())
}
