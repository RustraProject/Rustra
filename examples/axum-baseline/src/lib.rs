//! Reference implementation for the plaintext comparison.
use axum::{Router, routing::get};

pub fn router() -> Router {
    Router::new().route("/hello", get(|| async { "Hello, Rustra!" }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn reference_response() {
        for (path, expected) in [
            ("/hello", StatusCode::OK),
            ("/missing", StatusCode::NOT_FOUND),
        ] {
            let req = Request::get(path).body(Body::empty()).unwrap();
            let res = router().oneshot(req).await.unwrap();
            assert_eq!(res.status(), expected);
            if expected.is_success() {
                assert_eq!(res.headers()["content-type"], "text/plain; charset=utf-8");
                assert_eq!(
                    to_bytes(res.into_body(), 128).await.unwrap(),
                    "Hello, Rustra!"
                );
            }
        }
    }
}
