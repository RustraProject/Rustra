use axum::{
    Router,
    body::{Body, to_bytes},
    extract::FromRequestParts,
    http::{Method, Request},
    middleware::{Next, from_fn},
};
use controllers::{Options, Users, explicit, routes};
use kit::{
    config::Config,
    web::{RouteError, Routes},
};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

#[tokio::test]
async fn renamed_crate_produces_the_same_http_contract() {
    let settings = Config::new()
        .overlay("[messages]\nprefix='Hello'")
        .unwrap()
        .resolve()
        .unwrap();
    let opts = Options::from_settings(&settings).unwrap();
    assert_eq!(Users::show_uri(42), "/users/42");
    assert_eq!(Users::create_uri(), "/users/");
    let generated = routes(opts.prefix).unwrap().into_app().into_router();
    let manual = explicit("Hello".into()).unwrap().into_app().into_router();
    for (verb, path, status) in [
        ("GET", "/users/42", 200),
        ("POST", "/users/", 200),
        ("GET", "/users/NaN", 400),
        ("GET", "/users/", 405),
        ("GET", "/unknown", 404),
    ] {
        let req = || {
            Request::builder()
                .method(verb)
                .uri(path)
                .body(Body::empty())
                .unwrap()
        };
        let a = generated.clone().oneshot(req()).await.unwrap();
        let b = manual.clone().oneshot(req()).await.unwrap();
        assert_eq!(a.status(), status);
        assert_eq!(a.status(), b.status());
        assert_eq!(a.headers(), b.headers());
        let bytes = to_bytes(a.into_body(), 1024).await.unwrap();
        if path == "/users/42" {
            assert_eq!(bytes, "Hello 42");
        }
        assert_eq!(bytes, to_bytes(b.into_body(), 1024).await.unwrap());
    }
}

#[test]
fn rejects_duplicate_and_equivalent_templates() {
    let group = || routes(String::new()).unwrap();
    assert!(matches!(
        group().group(group()),
        Err(RouteError::Conflict(..))
    ));
    assert!(matches!(
        group().at(Method::GET, "/users/{other}", || async {}),
        Err(RouteError::Conflict(..))
    ));
    assert!(matches!(
        group().at(Method::GET, "no-slash", || async {}),
        Err(RouteError::Invalid(_))
    ));
}

struct Allowed;
impl FromRequestParts<()> for Allowed {
    type Rejection = axum::http::StatusCode;
    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &(),
    ) -> Result<Self, Self::Rejection> {
        let has = |k: &str| parts.headers.contains_key(k);
        if has("x-team") && (has("x-a") || has("x-b")) {
            Ok(Self)
        } else {
            Err(axum::http::StatusCode::FORBIDDEN)
        }
    }
}

#[tokio::test]
async fn integrates_with_axum_and_orders_layers() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = |label: &'static str| {
        let log = seen.clone();
        from_fn(move |request: Request<Body>, next: Next| {
            log.lock().unwrap().push(label);
            async move { next.run(request).await }
        })
    };
    let endpoint = Routes::new()
        .at(Method::GET, "/gated", |_: Allowed| async { "yes" })
        .unwrap()
        .layer(record("endpoint"));
    let group = routes(String::new())
        .unwrap()
        .group(endpoint)
        .unwrap()
        .layer(record("group"));
    let app = Router::new()
        .route("/old", axum::routing::get(|| async {}))
        .merge(group.into_app().into_router())
        .layer(record("app"));
    let req = Request::get("/gated")
        .header("x-team", "1")
        .header("x-b", "1")
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 200);
    assert_eq!(*seen.lock().unwrap(), ["app", "group", "endpoint"]);
    for (path, code) in [("/gated", 403), ("/old", 200)] {
        assert_eq!(
            app.clone()
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            code
        );
    }
}
