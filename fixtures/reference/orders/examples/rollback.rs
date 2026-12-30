//! Regression for an application handling an enqueue failure inside its transaction.
use rustra::{
    events::{Event, Retry},
    outbox::Store,
    postgres::{DataError, Database},
};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::connect(&std::env::var("DATABASE_URL")?, Default::default()).await?;
    let retry = Retry::new(2, Duration::from_millis(100), Duration::from_secs(1))?;
    let queue = Store::new(db.clone(), "rollback_test", retry, 1)?;
    queue.install().await?;
    let one = Event::new("probe", 1, "one", &1)?;
    let two = Event::new("probe", 1, "two", &2)?;
    let result = db
        .transaction(Default::default(), async |tx| {
            queue.enqueue(tx, &one).await?;
            // Simulate code that catches the full queue and returns success.
            assert_eq!(queue.enqueue(tx, &two).await, Err(DataError::Constraint));
            Ok(())
        })
        .await;
    assert_eq!(result, Err(DataError::RollbackOnly));
    assert_eq!(queue.pending().await?, 0);
    println!("Caught queue error still rolled back the first event");
    Ok(())
}
