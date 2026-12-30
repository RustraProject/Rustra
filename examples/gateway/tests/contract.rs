//! Run with cargo test --locked -p gateway-example. Only loopback sockets are used.
mod support;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use rustra::{
    discovery::Discovery,
    gateway::{CancellationToken, Error, Gateway},
    observability::Telemetry,
    resilience::{Budget, State},
    security::authorization::Identity,
};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use support::*;
use tokio::{task::JoinSet, time::sleep};
use tower::ServiceExt;

#[tokio::test]
async fn balancing_disconnect_open_probe_and_recovery() {
    let a = Service::new("a");
    let b = Service::new("b");
    let first = a.start(0).await;
    let second = b.start(0).await;
    let addr = first.addr;
    let mut cfg = settings(&[&first, &second]);
    cfg.failure_threshold = 1;
    cfg.cooldown = Duration::from_millis(600);
    let (pool, edge, _) = start(cfg).await;
    let client = http();
    let read = || client.get(edge.url("/read")).send();
    for expected in ["a", "b", "a", "b"] {
        assert_eq!(read().await.unwrap().text().await.unwrap(), expected);
    }
    first.stop().await;
    assert_eq!(read().await.unwrap().text().await.unwrap(), "b");
    assert_eq!(pool.status()[0].circuit, State::Open);
    pool.refresh().await.unwrap();
    assert!(!pool.status()[0].healthy);
    assert!(pool.ready());
    let _restored = a.start(addr.port()).await;
    pool.refresh().await.unwrap();
    assert!(pool.status()[0].healthy);
    wait_until(|| pool.status()[0].circuit == State::HalfOpen).await;
    for _ in 0..2 {
        read().await.unwrap();
    }
    assert_eq!(pool.status()[0].circuit, State::Closed);
    assert!(a.hits() > 2);
    a.ready(false);
    b.ready(false);
    pool.refresh().await.unwrap();
    assert!(!pool.ready());
    assert_eq!(read().await.unwrap().status(), 503);
    b.ready(true);
    pool.refresh().await.unwrap();
    assert_eq!(read().await.unwrap().text().await.unwrap(), "b");
}

#[tokio::test]
async fn single_attempt_timeout_fails_over_and_total_caps_retries() {
    let slow = Service::new("slow");
    let fast = Service::new("fast");
    let a = slow.start(0).await;
    let b = fast.start(0).await;
    slow.mode(Mode::Slow);
    let mut cfg = settings(&[&a, &b]);
    cfg.budget = Budget::new(
        Duration::from_millis(700),
        Duration::from_millis(250),
        6,
        Duration::from_millis(5),
    )
    .unwrap();
    cfg.failure_threshold = 10;
    let (gateway, edge, _) = start(cfg).await;
    let client = http();
    let now = Instant::now();
    let response = client.get(edge.url("/read")).send().await.unwrap();
    assert_eq!(response.text().await.unwrap(), "fast");
    assert!(now.elapsed() >= Duration::from_millis(240));
    assert_eq!((slow.hits(), fast.hits()), (1, 1));
    fast.mode(Mode::Slow);
    let now = Instant::now();
    assert_eq!(
        client.get(edge.url("/read")).send().await.unwrap().status(),
        504
    );
    let elapsed = now.elapsed();
    assert!(
        (Duration::from_millis(650)..Duration::from_millis(1300)).contains(&elapsed),
        "{elapsed:?}"
    );
    assert_eq!(slow.hits() + fast.hits(), 5);
    assert_eq!(gateway.active(), 0);
    println!("three timed attempts capped at {elapsed:?}");
}

#[tokio::test]
async fn retry_budget_and_write_contract() {
    let effects = Arc::new(Effects::default());
    let a = Service::shared("a", effects.clone());
    let b = Service::shared("b", effects.clone());
    let first = a.start(0).await;
    let second = b.start(0).await;
    let mut cfg = settings(&[&first, &second]);
    cfg.failure_threshold = 10;
    cfg.budget = Budget::new(4 * SECOND, SECOND, 3, Duration::from_millis(5)).unwrap();
    let (_, edge, _) = start(cfg).await;
    let client = http();
    a.mode(Mode::Fail);
    b.mode(Mode::Fail);
    assert_eq!(
        client.get(edge.url("/read")).send().await.unwrap().status(),
        503
    );
    assert_eq!((a.hits(), b.hits()), (2, 1));
    let post = |path| client.post(edge.url(path)).body("order");
    assert_eq!(
        post("/write")
            .header("idempotency-key", "untrusted")
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    assert_eq!(post("/orders").send().await.unwrap().status(), 503);
    assert_eq!(effects.plain.load(Ordering::SeqCst), 2);
    assert_eq!(a.hits() + b.hits(), 5);
    for value in ["bad key", "bad,key"] {
        assert_eq!(
            post("/orders")
                .header("idempotency-key", value)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert_eq!(
        post("/orders")
            .header("idempotency-key", "one")
            .header("idempotency-key", "two")
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(a.hits() + b.hits(), 5);
    a.mode(Mode::Normal);
    let result = post("/orders")
        .header("idempotency-key", "order-42")
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 200);
    assert_eq!(a.hits() + b.hits(), 7);
    assert_eq!(effects.keyed.lock().unwrap().len(), 1);
    for backend in [a, b] {
        let calls = backend.calls.lock().unwrap();
        let last = calls.last().unwrap();
        assert_eq!(last.headers["idempotency-key"], "order-42");
        assert_eq!(last.bytes, "order");
    }
}

#[tokio::test]
async fn ambiguous_write_timeout_and_retry_after_do_not_replay() {
    let a = Service::new("a");
    let b = Service::new("b");
    let first = a.start(0).await;
    let second = b.start(0).await;
    let mut cfg = settings(&[&first, &second]);
    cfg.budget = Budget::new(4 * SECOND, SECOND, 3, Duration::ZERO).unwrap();
    let (pool, edge, _) = start(cfg).await;
    let client = http();
    a.mode(Mode::Slow);
    // The effect has already happened when the upstream misses its deadline.
    let write = client
        .post(edge.url("/write"))
        .body("order")
        .send()
        .await
        .unwrap();
    assert_eq!(write.status(), 504);
    assert_eq!(a.effects.plain.load(Ordering::SeqCst), 1);
    assert_eq!((a.hits(), b.hits()), (1, 0));
    b.mode(Mode::RetryLater);
    let read = client.get(edge.url("/read")).send().await.unwrap();
    assert_eq!(read.status(), 503);
    assert_eq!(read.headers()["retry-after"], "30");
    assert_eq!((a.hits(), b.hits()), (1, 1));
    let bad_key = Request::post("/orders")
        .header("connection", "Idempotency-Key")
        .header("idempotency-key", "order-42")
        .body(Body::empty())
        .unwrap();
    assert_eq!(pool.router().oneshot(bad_key).await.unwrap().status(), 400);
    assert_eq!((a.hits(), b.hits()), (1, 1));
}

#[tokio::test]
async fn headers_identity_trace_and_size_limits() {
    let backend = Service::new("one");
    let server = backend.start(0).await;
    let (gateway, edge, obs) = start(settings(&[&server])).await;
    let client = http();
    let trace = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let response = client
        .get(edge.url("/read?target=http://invalid.test/foo"))
        .header("authorization", "Bearer untrusted")
        .header("cookie", "client=1")
        .header("x-rustra-subject", "spoof")
        .header("x-rustra-tenant", "other")
        .header("x-forwarded-host", "elsewhere")
        .header("baggage", "secret=value")
        .header("connection", "accept-language")
        .header("accept-language", "en")
        .header("traceparent", trace)
        .header("host", "invalid.test")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["etag"], "v1");
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert!(!response.headers().contains_key("set-cookie"));
    assert!(!response.headers().contains_key("x-debug"));
    {
        let calls = backend.calls.lock().unwrap();
        let seen = &calls[0];
        assert_eq!(seen.target, "/internal?target=http://invalid.test/foo");
        assert_eq!(seen.headers["host"], server.addr.to_string());
        for h in [
            "authorization",
            "cookie",
            "x-rustra-subject",
            "x-rustra-tenant",
            "x-forwarded-host",
            "baggage",
            "accept-language",
        ] {
            assert!(!seen.headers.contains_key(h), "{h} leaked");
        }
        let parent = seen.headers["traceparent"].to_str().unwrap();
        assert_eq!(&parent[..35], &trace[..35]);
        assert_ne!(parent, trace);
    }
    assert!(obs.metrics().render().unwrap().contains("/read"));
    assert_eq!(
        client
            .get(edge.url("/private"))
            .header("x-rustra-subject", "fake")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for (role, expiry, status) in [
        ("guest", u64::MAX, 403),
        ("member", 0, 401),
        ("member", u64::MAX, 200),
    ] {
        let user = Identity {
            subject: "alice".into(),
            tenant: Some("alpha".into()),
            roles: [role.into()].into(),
            scopes: Default::default(),
            expires_at: expiry,
        };
        let req = Request::get("/private")
            .extension(user)
            .header("x-rustra-subject", "fake")
            .body(Body::empty())
            .unwrap();
        let result = obs.instrument(gateway.router()).oneshot(req).await.unwrap();
        assert_eq!(result.status(), status);
    }
    assert_eq!(backend.hits(), 2);
    {
        let calls = backend.calls.lock().unwrap();
        assert_eq!(calls[1].headers["x-rustra-subject"], "alice");
        assert_eq!(calls[1].headers["x-rustra-tenant"], "alpha");
    }
    assert_eq!(
        client
            .post(edge.url("/read"))
            .send()
            .await
            .unwrap()
            .status(),
        405
    );
    assert_eq!(
        client
            .get(edge.url("/other"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(edge.url("/write"))
            .body("x".repeat(1025))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    assert_eq!(backend.hits(), 2);
    backend.mode(Mode::Redirect);
    let response = client.get(edge.url("/read")).send().await.unwrap();
    assert_eq!(response.status(), 302);
    assert!(!response.headers().contains_key("location"));
    backend.mode(Mode::Oversize);
    assert_eq!(
        client.get(edge.url("/read")).send().await.unwrap().status(),
        502
    );
    assert_eq!(backend.hits(), 4);
}

#[tokio::test]
async fn bounded_overload_and_inflight_cancellation() {
    let backend = Service::new("one");
    let server = backend.start(0).await;
    backend.mode(Mode::Slow);
    let mut cfg = settings(&[&server]);
    cfg.active = 1;
    cfg.waiting = 1;
    cfg.budget = Budget::new(6 * SECOND, 5 * SECOND, 1, Duration::ZERO).unwrap();
    let (gateway, _, _) = start(cfg).await;
    let request = |cancel: CancellationToken| {
        let req = Request::get("/read")
            .extension(cancel)
            .body(Body::empty())
            .unwrap();
        tokio::spawn(gateway.router().oneshot(req))
    };
    let active = CancellationToken::new();
    let queued = CancellationToken::new();
    let in_flight = request(active.clone());
    wait_until(|| backend.hits() == 1).await;
    let pending = request(queued.clone());
    wait_until(|| gateway.waiting() == 1).await;
    let mut tasks = JoinSet::new();
    for _ in 0..64 {
        tasks.spawn(
            gateway
                .router()
                .oneshot(Request::get("/read").body(Body::empty()).unwrap()),
        );
    }
    let mut rejected = 0;
    while let Some(res) = tasks.join_next().await {
        assert_eq!(res.unwrap().unwrap().status(), 503);
        rejected += 1;
    }
    assert_eq!(rejected, 64);
    assert_eq!(
        (gateway.active(), gateway.waiting(), backend.hits()),
        (1, 1, 1)
    );
    queued.cancel();
    assert_eq!(
        pending.await.unwrap().unwrap().status(),
        StatusCode::REQUEST_TIMEOUT
    );
    active.cancel();
    assert_eq!(
        in_flight.await.unwrap().unwrap().status(),
        StatusCode::REQUEST_TIMEOUT
    );
    assert_eq!((gateway.active(), gateway.waiting()), (0, 0));
    backend.mode(Mode::Normal);
    let again = request(CancellationToken::new()).await.unwrap().unwrap();
    assert_eq!(again.status(), 200);
    assert_eq!(backend.hits(), 2);
    assert_eq!(gateway.status()[0].circuit, State::Closed);
}

#[tokio::test]
async fn real_resolver_registry_reload_and_periodic_health() {
    let a = Service::new("a");
    let b = Service::new("b");
    let first = a.start(0).await;
    let second = b.start(0).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let store =
        |origin: String| std::fs::write(&path, serde_json::to_vec(&[origin]).unwrap()).unwrap();
    store(format!("http://localhost:{}", first.addr.port()));
    let mut cfg = settings(&[&first]);
    cfg.discovery = Discovery::registry(&path).unwrap();
    let (pool, edge, _) = start(cfg).await;
    let client = http();
    let read = || client.get(edge.url("/read")).send();
    assert_eq!(read().await.unwrap().text().await.unwrap(), "a");
    assert!(
        a.calls.lock().unwrap()[0].headers["host"]
            .to_str()
            .unwrap()
            .starts_with("localhost:")
    );
    store("https://invalid.test/forbidden/path".into());
    assert_eq!(pool.refresh().await.unwrap_err(), Error::Discovery);
    assert_eq!(read().await.unwrap().text().await.unwrap(), "a");
    store(second.url(""));
    let monitor = pool.clone();
    let stop = CancellationToken::new();
    let token = stop.clone();
    let task =
        tokio::spawn(async move { monitor.maintain(Duration::from_millis(100), token).await });
    wait_until(|| {
        pool.status()
            .iter()
            .any(|p| p.endpoint.address() == second.addr)
    })
    .await;
    assert_eq!(read().await.unwrap().text().await.unwrap(), "b");
    b.ready(false);
    wait_until(|| !pool.ready()).await;
    assert_eq!(read().await.unwrap().status(), 503);
    stop.cancel();
    task.await.unwrap().unwrap();
    assert_eq!((a.hits(), b.hits()), (2, 1));
}

#[tokio::test]
async fn duplicate_and_dynamic_routes_rejected_at_startup() {
    let backend = Service::new("one");
    let server = backend.start(0).await;
    for invalid in [false, true] {
        let mut cfg = settings(&[&server]);
        if invalid {
            cfg.routes[0].upstream_path = "//other".into();
        } else {
            cfg.routes.push(cfg.routes[0].clone());
        }
        assert!(matches!(
            Gateway::new(cfg, Telemetry::new("edge", None).unwrap()).await,
            Err(Error::Config)
        ));
    }
}

#[tokio::test]
async fn client_deadline_includes_body_after_headers() {
    use rustra::http_client::{Bytes, Client, Error as Transport, Limits};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = Discovery::hosts(&[&format!("http://{addr}")])
        .unwrap()
        .discover()
        .await
        .unwrap()
        .remove(0);
    let peer = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0; 1024];
        assert!(socket.read(&mut buf).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\na")
            .await
            .unwrap();
        sleep(SECOND).await;
    });
    let client = Client::new(endpoint, Limits::new(16, 16).unwrap()).unwrap();
    let req = Request::get("/").body(Bytes::new()).unwrap();
    let end = tokio::time::Instant::now() + Duration::from_millis(250);
    assert_eq!(
        client
            .send(req, end, &CancellationToken::new())
            .await
            .unwrap_err(),
        Transport::Timeout
    );
    peer.abort();
}

#[tokio::test]
async fn excluded_peer_does_not_skew_distribution() {
    let offline = Service::new("offline");
    let a = Service::new("a");
    let b = Service::new("b");
    offline.ready(false);
    let unavailable = offline.start(0).await;
    let first = a.start(0).await;
    let second = b.start(0).await;
    let (_, edge, _) = start(settings(&[&unavailable, &first, &second])).await;
    let client = http();
    for _ in 0..6 {
        assert_eq!(
            client.get(edge.url("/read")).send().await.unwrap().status(),
            200
        );
    }
    assert_eq!((offline.hits(), a.hits(), b.hits()), (0, 3, 3));
}
