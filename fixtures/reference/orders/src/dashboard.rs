use crate::AppState;
use axum::{extract::State, http::StatusCode, response::Html};
use rustra::postgres::DataError;
use std::fmt::Write;

async fn render(app: &AppState) -> Result<String, DataError> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT state,count(*) FROM order_view GROUP BY state ORDER BY state")
            .fetch_all(app.db.pool())
            .await?;
    let units: i64 = sqlx::query_scalar("SELECT coalesce(sum(available),0) FROM stock")
        .fetch_one(app.db.pool())
        .await?;
    let dead: i64 = sqlx::query_scalar("SELECT count(*) FROM rustra_dead_letters")
        .fetch_one(app.db.pool())
        .await?;
    let events = app.events.pending().await.map_err(|_| DataError::Query)?;
    let notices = app.mail.pending().await.map_err(|_| DataError::Query)?;
    let mut items = String::new();
    for (state, total) in rows {
        if state.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
            let _ = write!(
                items,
                "<tr><th scope='row'>{state}</th><td>{total}</td></tr>"
            );
        }
    }
    if items.is_empty() {
        items.push_str("<tr><td colspan='2'>No projected orders yet</td></tr>");
    }
    Ok(format!(
        include_str!("dashboard.html"),
        items = items,
        units = units,
        events = events,
        notices = notices,
        dead = dead
    ))
}
pub async fn show(State(app): State<AppState>) -> Result<Html<String>, StatusCode> {
    render(&app)
        .await
        .map(Html)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}
pub async fn metrics(State(app): State<AppState>) -> Result<String, StatusCode> {
    app.obs
        .metrics()
        .render()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}
