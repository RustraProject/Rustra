//! Diagnostic only. Use the same mutations as the API on a disposable lab database.
#[path = "../src/database/workload.rs"]
mod workload;

use rustra::postgres::{DataError, Database};
use std::time::Instant;

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DATABASE_URL")?;
    let db = Database::connect(&url, Default::default()).await?;
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(db.pool())
        .await?;
    if !name.starts_with("rustra_lab_") {
        return Err("Expected disposable profiling database".into());
    }
    let mut samples = Vec::with_capacity(1024);
    for i in 0..(32 + 1024) {
        let rollback = i % 4 == 3;
        let start = Instant::now();
        let mut entered = start;
        let mut finished = start;
        let result = db
            .transaction(Default::default(), async |tx| {
                entered = Instant::now();
                workload::change(tx.connection()).await?;
                finished = Instant::now();
                if rollback {
                    Err(DataError::InvalidInput)
                } else {
                    Ok(())
                }
            })
            .await;
        let end = Instant::now();
        match (rollback, result) {
            (false, Ok(())) | (true, Err(DataError::InvalidInput)) => {}
            _ => return Err("Unexpected transaction outcome".into()),
        }
        if i >= 32 {
            samples.push((
                rollback,
                (entered - start).as_nanos(),
                (finished - entered).as_nanos(),
                (end - finished).as_nanos(),
                (end - start).as_nanos(),
            ));
        }
    }
    for (rollback, begin, work, finish, total) in samples {
        println!("{} {begin} {work} {finish} {total}", u8::from(rollback));
    }
    Ok(())
}
