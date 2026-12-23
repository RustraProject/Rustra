use axum::{Router, body::Body, http::StatusCode, routing::get};
use rustra::error::{ApiError, protect};
use rustra_test::{TestApp, request};

#[tokio::test]
async fn validation_and_media_errors_precede_side_effects() {
    let app = TestApp::new(users::app().into_router());
    let json = "application/json";
    let good = r#"{"email":"a@example.test","name":"Sam"}"#;
    let big = "x".repeat(5000);
    for (input, media, status) in [
        ("{", json, 400),
        (r#"{"email":"invalid","name":""}"#, json, 422),
        (good, "text/plain", 415),
        (big.as_str(), json, 413),
        (good, json, 201),
        (good, json, 409),
    ] {
        let reply = app
            .send(
                request("POST", "/users")
                    .header("content-type", media)
                    .header("accept-language", "fa")
                    .body(Body::from(input.to_owned()))
                    .unwrap(),
            )
            .await;
        reply
            .assert_status(status)
            .assert_header("content-type", "application/json");
        let body = reply.json();
        if status == 201 {
            assert_eq!(body["id"], 1);
        } else {
            assert_eq!(
                body["trace_id"],
                reply.headers["x-trace-id"].to_str().unwrap()
            );
            assert!(body["code"].is_string());
            assert!(!body.to_string().contains("example.test"));
            if status == 422 {
                assert!(body["message"].as_str().unwrap().contains("نامعتبر"));
            }
        }
    }
    for (path, status) in [
        ("/users/1", 200),
        ("/users/2", 404),
        ("/users/abc", 400),
        ("/users?page=0", 422),
        ("/missing", 404),
    ] {
        let reply = app
            .send(request("GET", path).body(Body::empty()).unwrap())
            .await;
        reply.assert_status(status);
        if status != 200 {
            assert!(reply.json()["code"].is_string());
        }
    }
    let reply = app
        .send(request("GET", "/users?size=5").body(Body::empty()).unwrap())
        .await;
    assert_eq!(reply.json().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn extractor_and_middleware_errors_share_the_safe_boundary() {
    let app = TestApp::new(protect(
        Router::new()
            .route("/error", get(|| async { ApiError::internal() }))
            .route(
                "/raw",
                get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "sensitive SQL") }),
            )
            .route(
                "/blocked",
                get(|| async {}).layer(axum::middleware::from_fn(
                    |_: axum::extract::Request, _: axum::middleware::Next| async {
                        (StatusCode::FORBIDDEN, "private token")
                    },
                )),
            ),
        512,
    ));
    for (path, status) in [("/error", 500), ("/raw", 500), ("/blocked", 403)] {
        let res = app
            .send(request("GET", path).body(Body::empty()).unwrap())
            .await;
        res.assert_status(status);
        assert!(res.json()["trace_id"].is_string());
        assert!(!res.json().to_string().contains("SQL"));
        assert!(!res.json().to_string().contains("token"));
    }
}
