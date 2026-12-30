//! Preserve the legacy Axum endpoint and incrementally mount one Rustra route.
use axum::{Router, routing::get};
use rustra::web::App;
fn router() -> Router {
    let legacy = Router::new().route("/legacy", get(|| async { "legacy" }));
    let added = App::new().route("/hello", get(|| async { "Hello, Rustra!" }));
    legacy.nest("/v2", added.into_router())
}
#[tokio::main]
async fn main() -> std::io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8082".into());
    let tcp = tokio::net::TcpListener::bind(address).await?;
    println!("Listening on {}", tcp.local_addr()?);
    axum::serve(tcp, router()).await
}
