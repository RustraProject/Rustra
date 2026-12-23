use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    time::{Duration, timeout},
};
use tower::ServiceExt;

async fn response(router: Router) -> (StatusCode, String, Vec<u8>) {
    let res = router
        .oneshot(Request::get("/hello").body(Body::empty()).unwrap())
        .await
        .unwrap();
    (
        res.status(),
        res.headers()["content-type"].to_str().unwrap().to_owned(),
        to_bytes(res.into_body(), 1024).await.unwrap().to_vec(),
    )
}

#[tokio::test]
async fn matches_reference_and_handles_errors() {
    let router = hello::app().into_router();
    assert_eq!(
        response(router.clone()).await,
        response(axum_baseline::router()).await
    );
    for (method, path, status) in [
        ("GET", "/health/live", 200),
        ("GET", "/other", 404),
        ("POST", "/hello", 405),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap();
        assert_eq!(router.clone().oneshot(req).await.unwrap().status(), status);
    }
}

#[tokio::test]
async fn loopback_returns_http_and_stops() {
    timeout(Duration::from_secs(5), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, signal) = oneshot::channel();
        let task = tokio::spawn(hello::app().serve_on(listener, async { signal.await.unwrap() }));
        for (path, body) in [("/hello", "Hello, Rustra!"), ("/health/live", "ok")] {
            let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
            socket
                .write_all(
                    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .await
                .unwrap();
            let mut raw = String::new();
            socket.take(4096).read_to_string(&mut raw).await.unwrap();
            let (headers, actual) = raw.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with("HTTP/1.1 200 OK"));
            assert_eq!(actual, body);
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    })
    .await
    .expect("server failed to stop");
}
