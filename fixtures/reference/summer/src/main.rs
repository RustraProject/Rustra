#[path = "../../axum/src/handlers.rs"]
mod handlers;
use axum::{Router, middleware, routing::get};
use directory_core as core;
use summer::App;
use summer_web::{WebConfigurator, WebPlugin, finalize_router};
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
    // Keep Summer's plugin registration and router assembly. Bind our own ephemeral test port.
    let app = App::new()
        .use_config_str("[web]\nbinding = '127.0.0.1'")
        .add_plugin(WebPlugin)
        .add_router(router)
        .build()
        .await?;
    let service = finalize_router(&app, "");
    axum::serve(core::listen().await?, service).await?;
    Ok(())
}
