//! The local path never crosses a database boundary.
use crate::{AppState, Command, Snapshot};
use axum::{
    Json,
    extract::State,
    http::StatusCode as Code,
    response::{IntoResponse, Response},
};
use rustra::{
    events::Event,
    observability::tracing,
    outbox::Store,
    postgres::{DataError, Tx},
};

const PLACE: &str = "INSERT INTO purchases(request_id,sku,quantity,workflow,state,trace_id)
            VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING RETURNING *";
const CLAIM: &str = "UPDATE stock SET available=available-$2 WHERE sku=$1 AND available >= $2";
const MATCH: &str =
    "SELECT * FROM purchases WHERE request_id=$1 AND workflow=$2 AND sku=$3 AND quantity=$4";

pub async fn emit(queue: &Store, tx: &mut Tx<'_>, row: &Snapshot) -> Result<(), DataError> {
    let event = Event::new("purchase.changed", 1, &row.request_id, row)
        .map_err(|_| DataError::InvalidInput)?;
    queue.enqueue(tx, &event).await
}

pub async fn local(State(app): State<AppState>, Json(input): Json<Command>) -> Response {
    create(app, input, "local").await
}
pub async fn saga(State(app): State<AppState>, Json(input): Json<Command>) -> Response {
    create(app, input, "saga").await
}
async fn create(app: AppState, c: Command, workflow: &'static str) -> Response {
    if !c.valid() {
        return Code::UNPROCESSABLE_ENTITY.into_response();
    }
    let trace = tracing::current().map(|t| t.trace_id).unwrap_or_default();
    let local = workflow == "local";
    let result = app
        .db
        .transaction(Default::default(), async move |tx| {
            let created = sqlx::query_as::<_, Snapshot>(PLACE)
                .bind(&c.request_id)
                .bind(&c.sku)
                .bind(c.quantity)
                .bind(workflow)
                .bind(if local { "confirmed" } else { "pending" })
                .bind(&trace)
                .fetch_optional(tx.connection())
                .await?;
            let inserted = created.is_some();
            if inserted && local {
                let claimed = sqlx::query(CLAIM)
                    .bind(&c.sku)
                    .bind(c.quantity)
                    .execute(tx.connection())
                    .await?;
                if claimed.rows_affected() == 0 {
                    return Err(DataError::InvalidInput);
                }
            }
            let row = match created {
                Some(row) => row,
                // On conflict, read in a fresh statement so a concurrent
                // winner is visible under READ COMMITTED.
                None => sqlx::query_as(MATCH)
                    .bind(&c.request_id)
                    .bind(workflow)
                    .bind(&c.sku)
                    .bind(c.quantity)
                    .fetch_optional(tx.connection())
                    .await?
                    .ok_or(DataError::Conflict)?,
            };
            if inserted {
                emit(&app.events, tx, &row).await?;
            }
            Ok((row, inserted))
        })
        .await;
    match result {
        Ok((row, new)) => {
            let code = if !new {
                Code::OK
            } else if local {
                Code::CREATED
            } else {
                Code::ACCEPTED
            };
            (code, Json(row)).into_response()
        }
        Err(DataError::InvalidInput) => (Code::CONFLICT, "out_of_stock").into_response(),
        Err(DataError::Conflict) => (Code::CONFLICT, "idempotency_conflict").into_response(),
        Err(_) => Code::SERVICE_UNAVAILABLE.into_response(),
    }
}
