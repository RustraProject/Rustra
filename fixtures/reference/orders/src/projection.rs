//! The version check and the notification enqueue share a transaction.
//! Replayed messages cannot regress a projection or enqueue another email.
use crate::{AppState, Snapshot};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode as Code,
    response::{IntoResponse, Response},
};
use rustra::{
    events::{Error, Event, Publisher, async_trait},
    notification::Notice,
    observability::tracing::Operation,
    postgres::DataError,
};
use std::time::Duration;

const PROJECT: &str = "INSERT INTO order_view AS v (request_id,sku,quantity,state,revision,trace_id)
                 VALUES($1,$2,$3,$4,$5,$6)
                 ON CONFLICT(request_id) DO UPDATE SET state=excluded.state,revision=excluded.revision
                 WHERE v.revision<excluded.revision";

pub struct Project(pub AppState);
#[async_trait]
impl Publisher for Project {
    async fn publish(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let event = Event::decode(bytes)?;
        let s: Snapshot = event.read("purchase.changed", 1)?;
        if event.correlation() != s.request_id {
            return Err(Error::Invalid);
        }
        let mail = self.0.mail.clone();
        self.0
            .db
            .transaction(Default::default(), async move |tx| {
                let changed = sqlx::query(PROJECT)
                    .bind(&s.request_id)
                    .bind(&s.sku)
                    .bind(s.quantity)
                    .bind(&s.state)
                    .bind(s.revision)
                    .bind(&s.trace_id)
                    .execute(tx.connection())
                    .await?
                    .rows_affected();
                if changed == 1
                    && matches!(s.state.as_str(), "confirmed" | "cancelled" | "sold_out")
                {
                    let notice = Notice {
                        to: "customer@example.test".into(),
                        locale: "en".into(),
                        subject_key: s.state.clone(),
                        body_key: "update".into(),
                    };
                    notice.enqueue(&mail, tx, &s.request_id).await?;
                }
                Ok::<(), DataError>(())
            })
            .await
            .map_err(|_| Error::Unavailable)
    }
}

pub async fn read(State(app): State<AppState>, Path(id): Path<String>) -> Result<Response, Code> {
    // A revisioned key prevents a late cache fill from obscuring a newer commit.
    let revision: Option<i32> = app
        .obs
        .sql(
            Operation::Select,
            sqlx::query_scalar("SELECT revision FROM order_view WHERE request_id=$1")
                .bind(&id)
                .fetch_optional(app.db.pool()),
        )
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let revision = revision.ok_or(Code::NOT_FOUND)?;
    let key = format!("{id}.{revision}");
    if let Ok(Some(bytes)) = app.cache.get(&key).await {
        let item: Snapshot =
            serde_json::from_slice(&bytes).map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        return Ok(([("x-cache", "hit")], Json(item)).into_response());
    }
    let item: Snapshot = sqlx::query_as("SELECT * FROM order_view WHERE request_id=$1")
        .bind(id)
        .fetch_one(app.db.pool())
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    if item.revision == revision
        && let Ok(bytes) = serde_json::to_vec(&item)
    {
        let _ = app.cache.put(&key, &bytes, Duration::from_secs(30)).await;
    }
    Ok(([("x-cache", "miss")], Json(item)).into_response())
}
