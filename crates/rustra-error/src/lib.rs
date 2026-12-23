//! A consistent error boundary for HTTP applications.
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request},
    http::{StatusCode, header},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

pub type ApiResult<T> = Result<T, ApiError>;

pub struct Created<T>(pub T);
impl<T: Serialize> IntoResponse for Created<T> {
    fn into_response(self) -> Response {
        (StatusCode::CREATED, Json(self.0)).into_response()
    }
}
pub struct NoContent;
impl IntoResponse for NoContent {
    fn into_response(self) -> Response {
        StatusCode::NO_CONTENT.into_response()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Violation {
    pub field: String,
    pub code: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct ApiError {
    #[serde(skip)]
    status: StatusCode,
    code: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fields: Vec<Violation>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str) -> Self {
        Self {
            status,
            code,
            fields: Vec::new(),
        }
    }

    pub fn invalid(fields: Vec<Violation>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code: "invalid_fields",
            fields,
        }
    }

    pub fn internal() -> Self {
        Self::status(StatusCode::INTERNAL_SERVER_ERROR)
    }

    pub fn status(status: StatusCode) -> Self {
        let code = match status.as_u16() {
            400 => "bad_request",
            401 => "unauthorized",
            403 => "forbidden",
            404 => "not_found",
            405 => "method_not_allowed",
            409 => "conflict",
            413 => "body_too_large",
            415 => "unsupported_media",
            422 => "invalid_fields",
            429 => "rate_limited",
            500..=599 => "internal_error",
            _ => "request_failed",
        };
        Self::new(status, code)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut res = (self.status, Json(&self)).into_response();
        res.extensions_mut().insert(self);
        res
    }
}

#[derive(Serialize)]
struct Problem {
    trace_id: String,
    message: &'static str,
    #[serde(flatten)]
    error: ApiError,
}

/// Correlation supplied by an outer tracing layer, never read from a raw request header.
#[derive(Clone)]
pub struct TraceId(pub String);

static TRACE: AtomicU64 = AtomicU64::new(1);

async fn boundary(req: Request, next: Next) -> Response {
    let fa = req
        .headers()
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.starts_with("fa"));
    let id = req
        .extensions()
        .get::<TraceId>()
        .map(|id| id.0.clone())
        .unwrap_or_else(|| format!("{:016x}", TRACE.fetch_add(1, Ordering::Relaxed)));
    let mut res = next.run(req).await;
    let status = res.status();
    if status.is_client_error() || status.is_server_error() {
        let error = res
            .extensions_mut()
            .remove::<ApiError>()
            .unwrap_or_else(|| ApiError::status(status));
        if status.is_server_error() {
            tracing::error!(trace_id=%id,status=status.as_u16(),"HTTP request failed");
        }
        let message = match (status.as_u16(), fa) {
            (422, true) => "ورودی نامعتبر است",
            (422, false) => "Invalid input",
            (500..=599, true) => "خطای داخلی سرویس",
            (500..=599, false) => "Internal service error",
            (_, true) => "درخواست رد شد",
            _ => "Request rejected",
        };
        let mut safe = (
            status,
            Json(Problem {
                trace_id: id.clone(),
                message,
                error,
            }),
        )
            .into_response();
        for key in [header::ALLOW, header::WWW_AUTHENTICATE, header::RETRY_AFTER] {
            if let Some(value) = res.headers().get(&key) {
                safe.headers_mut().insert(key, value.clone());
            }
        }
        res = safe;
    }
    if let Ok(value) = id.parse() {
        res.headers_mut().insert("x-trace-id", value);
    }
    res
}

/// Apply last to normalize handler, extractor, middleware and routing failures.
pub fn protect(router: Router, max_bytes: usize) -> Router {
    router
        .layer(DefaultBodyLimit::max(max_bytes))
        .layer(tower_http::limit::RequestBodyLimitLayer::new(max_bytes))
        .layer(from_fn(boundary))
}
