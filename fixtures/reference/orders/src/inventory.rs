//! The inventory process only has credentials for its own database.
use crate::{Command, Result, serve};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode as Code,
    routing::post,
};
use rustra::{
    observability::Telemetry,
    postgres::{DataError, Database, Tx},
};

#[derive(Clone)]
struct Inventory {
    db: Database,
    interrupt: Option<String>,
}

async fn apply(tx: &mut Tx<'_>, action: &str, c: &Command) -> std::result::Result<Code, DataError> {
    if action == "reserve" {
        let created =
            sqlx::query("INSERT INTO reservations VALUES ($1,$2,$3,'held') ON CONFLICT DO NOTHING")
                .bind(&c.request_id)
                .bind(&c.sku)
                .bind(c.quantity)
                .execute(tx.connection())
                .await?
                .rows_affected();
        if created == 1 {
            let changed = sqlx::query(
                "UPDATE remote_stock SET available=available-$2 WHERE sku=$1 AND available >= $2",
            )
            .bind(&c.sku)
            .bind(c.quantity)
            .execute(tx.connection())
            .await?
            .rows_affected();
            if changed == 0 {
                sqlx::query("UPDATE reservations SET state='unavailable' WHERE request_id=$1")
                    .bind(&c.request_id)
                    .execute(tx.connection())
                    .await?;
            }
        }
    }
    let Some((sku, qty, status)) = sqlx::query_as::<_, (String, i32, String)>(
        "SELECT sku,quantity,state FROM reservations WHERE request_id=$1 FOR UPDATE",
    )
    .bind(&c.request_id)
    .fetch_optional(tx.connection())
    .await?
    else {
        return Ok(Code::NOT_FOUND);
    };
    if sku != c.sku || qty != c.quantity {
        return Ok(Code::CONFLICT);
    }
    match (action, status.as_str()) {
        ("reserve", "unavailable") => return Ok(Code::UNPROCESSABLE_ENTITY),
        ("reserve", "held" | "committed") | ("release", "released") | ("confirm", "committed") => {
            return Ok(Code::NO_CONTENT);
        }
        ("confirm", "held") => {
            // A product can be withdrawn after reservation, before the sale is confirmed.
            let allowed: bool =
                sqlx::query_scalar("SELECT sale_allowed FROM remote_stock WHERE sku=$1 FOR UPDATE")
                    .bind(sku)
                    .fetch_one(tx.connection())
                    .await?;
            if !allowed {
                return Ok(Code::UNPROCESSABLE_ENTITY);
            }
        }
        ("release", "held") => {
            sqlx::query(
                "UPDATE remote_stock SET available=available+$2 WHERE sku=$1 RETURNING available",
            )
            .bind(sku)
            .bind(qty)
            .fetch_one(tx.connection())
            .await?;
        }
        _ => return Ok(Code::CONFLICT),
    }
    sqlx::query("UPDATE reservations SET state=$2 WHERE request_id=$1")
        .bind(&c.request_id)
        .bind(if action == "confirm" {
            "committed"
        } else {
            "released"
        })
        .execute(tx.connection())
        .await?;
    Ok(Code::NO_CONTENT)
}

async fn handle(
    State(s): State<Inventory>,
    Path(action): Path<String>,
    Json(c): Json<Command>,
) -> Code {
    if !c.valid() || !matches!(action.as_str(), "reserve" | "release" | "confirm") {
        return Code::BAD_REQUEST;
    }
    let result =
        s.db.transaction(Default::default(), async |tx| apply(tx, &action, &c).await)
            .await;
    if matches!(result, Ok(Code::NO_CONTENT)) && s.interrupt.as_deref() == Some(&action) {
        // Explicit fault-injection mode. The database committed, the caller has no receipt.
        std::process::exit(74);
    }
    result.unwrap_or(Code::SERVICE_UNAVAILABLE)
}
pub async fn start(db: Database, interrupt: Option<String>) -> Result {
    db.migrate(&sqlx::migrate!("./inventory")).await?;
    let obs = Telemetry::new("reference-inventory", None)?;
    let app = Router::new()
        .route("/stock/{action}", post(handle))
        .with_state(Inventory { db, interrupt });
    serve(obs.instrument(app)).await?;
    obs.shutdown().await;
    Ok(())
}
