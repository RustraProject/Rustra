//! Durable orchestration. Lease a single step, perform I/O outside the SQL
//! transaction, then atomically advance the revision and enqueue its event.
use crate::{AppState, Command, Result, Snapshot, commands};
use axum::http::StatusCode as Code;
use rustra::{
    http_client::{Bytes, CancellationToken, http::Request},
    postgres::DataError,
};
use tokio::time::{Duration, Instant};

fn transition(before: &str, status: Code) -> Option<&'static str> {
    match (before, status) {
        ("pending", Code::NO_CONTENT) => Some("reserved"),
        ("pending", Code::UNPROCESSABLE_ENTITY) => Some("sold_out"),
        ("reserved", Code::NO_CONTENT) => Some("confirmed"),
        ("reserved", Code::UNPROCESSABLE_ENTITY) => Some("compensating"),
        ("compensating", Code::NO_CONTENT) => Some("cancelled"),
        _ => None,
    }
}

pub async fn step(app: &AppState) -> Result<bool> {
    let Some(remote) = &app.remote else {
        return Ok(false);
    };
    let row: Option<Snapshot> = sqlx::query_as(
        "UPDATE purchases SET due=clock_timestamp()+interval '3 seconds'
         WHERE request_id=(SELECT request_id FROM purchases
            WHERE state IN ('pending','reserved','compensating') AND due<=clock_timestamp()
            ORDER BY due,request_id FOR UPDATE SKIP LOCKED LIMIT 1)
         RETURNING *",
    )
    .fetch_optional(app.db.pool())
    .await?;
    let Some(row) = row else { return Ok(false) };
    let path = match row.state.as_str() {
        "pending" => "/stock/reserve",
        "reserved" => "/stock/confirm",
        "compensating" => "/stock/release",
        _ => return Err("unexpected workflow state".into()),
    };
    let body = Command {
        request_id: row.request_id.clone(),
        sku: row.sku,
        quantity: row.quantity,
    };
    let request = Request::post(path)
        .header("content-type", "application/json")
        .body(Bytes::from(serde_json::to_vec(&body)?))?;
    let response = remote
        .send(
            request,
            Instant::now() + Duration::from_secs(2),
            &CancellationToken::new(),
        )
        .await?;
    let Some(next) = transition(&row.state, response.status()) else {
        return Err("inventory did not acknowledge the step".into());
    };
    let queue = app.events.clone();
    app.db
        .transaction(Default::default(), async move |tx| {
            let changed: Option<Snapshot> = sqlx::query_as(
                "UPDATE purchases SET revision=revision+1, state=$3, due=clock_timestamp()
             WHERE request_id=$1 AND revision=$2 RETURNING *",
            )
            .bind(&row.request_id)
            .bind(row.revision)
            .bind(next)
            .fetch_optional(tx.connection())
            .await?;
            if let Some(snapshot) = changed {
                commands::emit(&queue, tx, &snapshot).await?;
            }
            Ok::<(), DataError>(())
        })
        .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_responses_never_cancel_or_confirm() {
        for before in ["pending", "reserved", "compensating"] {
            for status in [
                Code::CONFLICT,
                Code::TOO_MANY_REQUESTS,
                Code::SERVICE_UNAVAILABLE,
                Code::GATEWAY_TIMEOUT,
            ] {
                assert!(transition(before, status).is_none());
            }
        }
        assert_eq!(
            transition("reserved", Code::UNPROCESSABLE_ENTITY),
            Some("compensating")
        );
        assert_eq!(
            transition("compensating", Code::NO_CONTENT),
            Some("cancelled")
        );
    }
}
