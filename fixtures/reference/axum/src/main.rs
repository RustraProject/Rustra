mod handlers;
use axum::{Router, middleware, routing::get};
use directory_core as core;
#[tokio::main]
async fn main() -> core::Result {
    let Some(pool) = core::connect().await? else {
        return Ok(());
    };
    let users = Router::new()
        .route("/users", get(handlers::list).post(handlers::create))
        .route("/users/{id}", get(handlers::one))
        .with_state(pool);
    let router = core::protect(users)?
        .route("/openapi.json", get(core::contract))
        .layer(middleware::from_fn(core::errors));
    axum::serve(core::listen().await?, router).await?;
    Ok(())
}
