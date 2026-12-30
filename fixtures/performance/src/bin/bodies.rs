//! Same payloads and process controls for the HTTP/1 write strategy comparison.
use axum::{Router, body::Body, routing::get};
use futures_util::stream;
use std::{convert::Infallible, io};
use tokio::sync::oneshot;

const BLOCK: &[u8] = &[b'x'; 16 * 1024];
const LARGE: &[u8] = &[b'x'; 1024 * 1024];

fn routes() -> Router {
    Router::new()
        .route(
            "/ticks",
            get(|| async {
                Body::from_stream(stream::unfold(0, |index| async move {
                    if index == 5 {
                        return None;
                    }
                    if index != 0 {
                        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
                    }
                    Some((Ok::<_, Infallible>("tick\n"), index + 1))
                }))
            }),
        )
        .route("/large", get(|| async { Body::from(LARGE) }))
        .route(
            "/stream",
            get(|| async {
                Body::from_stream(stream::iter((0..64).map(|_| Ok::<_, Infallible>(BLOCK))))
            }),
        )
}

#[tokio::main(worker_threads = 2)]
async fn main() -> io::Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let (stop, closed) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = io::stdin().read_line(&mut String::new());
        let _ = stop.send(());
    });
    let shutdown = async {
        let _ = closed.await;
    };
    println!("Listening on {}", listener.local_addr()?);
    match std::env::var("PERF_TRANSPORT").as_deref() {
        Ok("raw") => {
            axum::serve(listener, routes())
                .with_graceful_shutdown(shutdown)
                .await
        }
        Ok("framework") => {
            rustra::web::App::new()
                .merge(routes())
                .serve_on(listener, shutdown)
                .await
        }
        _ => Err(io::Error::other("Set PERF_TRANSPORT to raw or framework")),
    }
}
