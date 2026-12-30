//! Integration contract. Only run through tools/background.py in disposable services.
mod administration;
mod notices;
mod transfers;
mod workers;

use rustra::postgres::{Database, sqlx};
use std::env;
type Result<T = (), E = Box<dyn std::error::Error + Send + Sync>> = std::result::Result<T, E>;

#[tokio::main]
async fn main() -> Result {
    let url = env::var("RUSTRA_TEST_DATABASE_URL")?;
    let db = Database::connect(&url, Default::default()).await?;
    match env::args().nth(1).as_deref() {
        Some("start") => {
            for schema in [
                rustra::jobs::SCHEMA,
                rustra::scheduler::SCHEMA,
                rustra::batch::SCHEMA,
                rustra::admin::SCHEMA,
                "CREATE TABLE effects(label text NOT NULL);
                 CREATE TABLE imported(position bigint PRIMARY KEY);",
            ] {
                sqlx::raw_sql(schema).execute(db.pool()).await?;
            }
            workers::start(&db).await?;
            return Err("interrupted worker unexpectedly returned".into());
        }
        Some("resume") => {
            workers::resume(&db).await?;
            notices::check(&db).await?;
            administration::check(&db).await?;
            transfers::check().await?;
        }
        _ => return Err("expected start or resume".into()),
    }
    Ok(())
}
