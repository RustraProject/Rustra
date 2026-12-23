use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    routing::get,
};
use rustra_events::{Event, FutureExt};
use rustra_observability::{
    Telemetry,
    tracing::{current, inject},
};
use tower::ServiceExt;

#[tokio::test]
async fn request_trace_round_trips_through_the_wire_without_baggage() {
    let telemetry = Telemetry::new("order-service", None).unwrap();
    let app = telemetry.instrument(Router::new().route(
        "/",
        get(|| async {
            Event::new("order.created", 1, &current().unwrap().request_id, &10)
                .unwrap()
                .encode()
                .unwrap()
        }),
    ));
    let request = Request::builder()
        .uri("/")
        .header(
            "traceparent",
            "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        )
        .header("baggage", "name=private")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let id = response.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
    assert!(!std::str::from_utf8(&bytes).unwrap().contains("private"));
    let event = Event::decode(&bytes).unwrap();
    assert_eq!(id, event.correlation());
    let mut outbound = axum::http::HeaderMap::new();
    async { inject(&mut outbound) }
        .with_context(event.context())
        .await;
    assert_eq!(
        outbound["traceparent"],
        format!("00-0123456789abcdef0123456789abcdef-{id}-01")
    );
    assert!(current().is_none());
}
