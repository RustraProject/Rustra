use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode},
    routing::get,
};
use rustra_context::Lifecycle;
use rustra_core::Phase;
use rustra_observability::{Telemetry, health::Health, otlp::Export, tracing::current};
use std::time::Duration;
use tokio::{net::TcpListener, time::timeout};
use tower::ServiceExt;

async fn call(router: &Router, path: &str) -> StatusCode {
    router
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn phase_and_dependency_health_are_independent() {
    let mut lifecycle = Lifecycle::default();
    let health = Health::new(lifecycle.context());
    let app = health.routes();
    assert_eq!(call(&app, "/health/startup").await, 503);
    assert_eq!(call(&app, "/health/ready").await, 503);
    assert_eq!(call(&app, "/health/live").await, 200);
    lifecycle.transition(Phase::Ready);
    for path in ["/health/live", "/health/ready", "/health/startup"] {
        assert_eq!(call(&app, path).await, 200);
    }
    let stalled = health.require(std::future::pending).routes();
    assert_eq!(
        timeout(Duration::from_secs(2), call(&stalled, "/health/ready"))
            .await
            .unwrap(),
        503
    );
    assert_eq!(call(&stalled, "/health/live").await, 200);
    lifecycle.transition(Phase::Stopping);
    assert_eq!(call(&app, "/health/ready").await, 503);
    assert_eq!(call(&app, "/health/live").await, 200);
    lifecycle.transition(Phase::Stopped);
    assert_eq!(call(&app, "/health/live").await, 503);
}

#[tokio::test]
async fn parent_propagation_error_correlation_and_bounded_labels() {
    let obs = Telemetry::new("test", None).unwrap();
    let routes = Router::new().route(
        "/people/{user}",
        get(|| async {
            let ids = current().unwrap();
            assert_eq!(ids.trace_id, "0123456789abcdef0123456789abcdef");
            StatusCode::INTERNAL_SERVER_ERROR
        }),
    );
    let app = obs.instrument(rustra_error::protect(routes, 1024));
    let req = Request::builder()
        .uri("/people/sensitive-user?key=private-value")
        .header(
            "traceparent",
            "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        )
        .header("x-request-id", "untrusted")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 500);
    assert_eq!(
        res.headers()["x-trace-id"],
        "0123456789abcdef0123456789abcdef"
    );
    assert_ne!(res.headers()["x-request-id"], "untrusted");
    let json: serde_json::Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(json["trace_id"], "0123456789abcdef0123456789abcdef");
    assert!(current().is_none());
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::from_bytes(b"SECRETVERB").unwrap())
                .uri("/sensitive-user")
                .header("traceparent", "not-valid")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.headers()["x-trace-id"].len(), 32);
    let s = obs.metrics().render().unwrap();
    for secret in [
        "sensitive-user",
        "private-value",
        "SECRETVERB",
        "0123456789abcdef",
    ] {
        assert!(!s.contains(secret));
    }
    assert!(s.contains("/people/{user}") && s.contains("unmatched") && s.contains("OTHER"));
    assert!(s.contains("rustra_http_request_duration_seconds_bucket"));
}

#[tokio::test]
async fn stalled_exporter_never_backpressures_requests_or_shutdown() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut export = Export::new(format!(
        "http://{}/v1/traces",
        listener.local_addr().unwrap()
    ));
    export.capacity = 3;
    export.flush_timeout = Duration::from_millis(100);
    export.request_timeout = Duration::from_secs(15);
    let obs = Telemetry::new("test", Some(export)).unwrap();
    let app = obs.instrument(Router::new().route("/", get(|| async { "ok" })));
    assert_eq!(call(&app, "/").await, 200);
    let (_socket, _) = timeout(Duration::from_secs(3), listener.accept())
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(2), async {
        for _ in 0..50 {
            assert_eq!(call(&app, "/").await, 200);
        }
    })
    .await
    .unwrap();
    assert!(obs.metrics().dropped() >= 47);
    assert!(
        !timeout(Duration::from_secs(1), obs.shutdown())
            .await
            .unwrap()
    );
    assert_eq!(obs.metrics().dropped(), 51);
}

#[test]
fn reject_ambiguous_service_names_and_invalid_queues() {
    assert!(Telemetry::new("user/42", None).is_err());
    let mut cfg = Export::new("http://127.0.0.1:4318/v1/traces");
    cfg.capacity = 0;
    assert!(Telemetry::new("test", Some(cfg)).is_err());
}
