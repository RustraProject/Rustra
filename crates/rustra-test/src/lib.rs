//! In-process integration client with bounded response capture.
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, Request, StatusCode},
};
use tower::ServiceExt;

#[derive(Clone)]
pub struct TestApp(Router);
impl TestApp {
    pub fn new(router: Router) -> Self {
        Self(router)
    }
    pub async fn send(&self, req: Request<Body>) -> Response {
        let res = self
            .0
            .clone()
            .oneshot(req)
            .await
            .expect("infallible router");
        let (parts, body) = res.into_parts();
        Response {
            status: parts.status,
            headers: parts.headers,
            body: to_bytes(body, 1024 * 1024)
                .await
                .expect("response exceeds 1 MiB or failed to stream"),
        }
    }
}
pub struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}
impl Response {
    pub fn assert_status(&self, code: u16) -> &Self {
        assert_eq!(self.status, code);
        self
    }
    pub fn assert_header(&self, key: &str, value: &str) -> &Self {
        assert_eq!(self.headers[key], value);
        self
    }
    pub fn assert_body(&self, value: &str) -> &Self {
        assert_eq!(self.body, value);
        self
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("expected JSON response")
    }
}
pub use axum::http::request::Builder;
pub fn request(method: &str, uri: &str) -> Builder {
    Request::builder().method(method).uri(uri)
}
