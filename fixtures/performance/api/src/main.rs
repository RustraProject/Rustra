//! Raw Axum, P05 users with SQLx routes, and Rustra. Build separately.
#[path = "../../control.rs"]
mod control;
mod database;
#[cfg(not(feature = "p05"))]
mod socket;

use axum::{Json, http::StatusCode as Code, routing::post};
#[cfg(not(feature = "p05"))]
use axum::{Router, routing::get};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[cfg_attr(
    any(feature = "framework", feature = "p05"),
    derive(rustra::prelude::Validate)
)]
struct Input {
    #[cfg_attr(any(feature = "framework", feature = "p05"), validate(non_empty))]
    name: String,
    #[cfg_attr(any(feature="framework",feature="p05"),validate(custom=valid_contact))]
    email: String,
}

fn valid_contact(text: &str) -> bool {
    text.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && domain.contains('.')
            && !domain.contains('@')
            && !text.contains(char::is_whitespace)
    })
}

#[cfg(any(feature = "framework", feature = "p05"))]
async fn json(
    input: Result<rustra::validation::Validated<Input>, rustra::error::ApiError>,
) -> Result<Json<Input>, Code> {
    input
        .map(|v| Json(v.into_inner()))
        .map_err(|_| Code::UNPROCESSABLE_ENTITY)
}
#[cfg(not(any(feature = "framework", feature = "p05")))]
async fn json(Json(input): Json<Input>) -> Result<Json<Input>, Code> {
    if input.name.trim().is_empty() || !valid_contact(&input.email) {
        return Err(Code::UNPROCESSABLE_ENTITY);
    }
    Ok(Json(input))
}

#[cfg(not(feature = "p05"))]
fn authorization() -> Router {
    use axum::{extract::Path, http::HeaderMap};
    #[cfg(feature = "framework")]
    let policy = rustra::security::authorization::Policy::authenticated()
        .scope("records")
        .role("writer")
        .tenant("room");
    Router::new().route(
        "/auth/{room}",
        get(move |Path(room): Path<String>, headers: HeaderMap| {
            let writer = match headers.get("x-identity").map(|v| v.as_bytes()) {
                Some(b"writer") => true,
                Some(b"reader") => false,
                _ => return std::future::ready(Code::UNAUTHORIZED),
            };
            #[cfg(feature = "framework")]
            let allowed = policy.permits(
                &socket::identity(writer),
                &std::collections::HashMap::from([("room".to_owned(), room)]),
            );
            #[cfg(not(feature = "framework"))]
            let allowed = writer && room == "demo";
            std::future::ready(if allowed {
                Code::NO_CONTENT
            } else {
                Code::FORBIDDEN
            })
        }),
    )
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sql = database::routes(&std::env::var("DATABASE_URL")?).await?;
    #[cfg(feature = "p05")]
    let sql = rustra::error::protect(sql, 4096);
    let router = sql.route("/json", post(json));
    #[cfg(not(feature = "p05"))]
    let router = router
        .merge(authorization())
        .route("/ws", get(socket::upgrade));
    #[cfg(feature = "p05")]
    let router = users::app().into_router().merge(router);
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let stop = control::shutdown();
    println!("Listening on {}", socket.local_addr()?);
    #[cfg(any(feature = "framework", feature = "p05"))]
    {
        let app = rustra::web::App::new().merge(router);
        if std::env::var("PERF_TRANSPORT").as_deref() == Ok("ws") {
            // HTTP/1 upgrades need an owning listener. Use the same WebSocket
            // transport on both sides to isolate P14 subscription and fanout.
            axum::serve(socket, app.into_router())
                .with_graceful_shutdown(stop)
                .await?;
        } else {
            app.serve_on(socket, stop).await?;
        }
    }
    #[cfg(not(any(feature = "framework", feature = "p05")))]
    axum::serve(socket, router)
        .with_graceful_shutdown(stop)
        .await?;
    Ok(())
}
