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

/// A shared Unix millisecond clock for polling and lease tests.
#[derive(Clone, Default)]
pub struct ManualClock(std::sync::Arc<std::sync::atomic::AtomicI64>);
impl ManualClock {
    pub fn at(ms: i64) -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicI64::new(ms)))
    }
    pub fn now_ms(&self) -> i64 {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
    pub fn advance(&self, ms: u64) {
        use std::sync::atomic::Ordering::SeqCst;
        self.0
            .fetch_update(SeqCst, SeqCst, |value| {
                Some(value.saturating_add_unsigned(ms))
            })
            .expect("update always returns a value");
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn shared_time_does_not_wrap() {
        let a = super::ManualClock::at(-10);
        let b = a.clone();
        b.advance(11);
        assert_eq!(a.now_ms(), 1);
        b.advance(u64::MAX);
        assert_eq!(a.now_ms(), i64::MAX);
    }
}
