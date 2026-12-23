//! Validated inputs and pagination.
use axum::extract::{FromRequest, Request};
pub use axum::{
    Form, Json,
    body::Body,
    extract::{Multipart, Query},
    http::HeaderMap,
};
pub use rustra_error::Violation;
use rustra_error::{ApiError, ApiResult};
use serde::{Deserialize, de::DeserializeOwned};

pub trait Validate {
    fn violations(&self) -> Vec<Violation>;
    fn validate(&self) -> ApiResult<()> {
        let issues = self.violations();
        if issues.is_empty() {
            Ok(())
        } else {
            Err(ApiError::invalid(issues))
        }
    }
}

pub struct Validated<T>(T);
impl<T> Validated<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T: DeserializeOwned + Validate + Send, S: Send + Sync> FromRequest<S> for Validated<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, state: &S) -> ApiResult<Self> {
        let Json(value) = Json::<T>::from_request(req, state)
            .await
            .map_err(|e| ApiError::status(e.status()))?;
        value.validate()?;
        Ok(Self(value))
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pagination {
    pub page: u32,
    pub size: u16,
}
impl Default for Pagination {
    fn default() -> Self {
        Self { page: 1, size: 20 }
    }
}
impl Pagination {
    pub fn bounds(self) -> ApiResult<(usize, usize)> {
        let size = self.size as usize;
        if !(1..=100).contains(&size) {
            return Err(ApiError::invalid(vec![Violation {
                field: "size".into(),
                code: "out_of_range",
            }]));
        }
        let start = (self.page as usize)
            .checked_sub(1)
            .and_then(|p| p.checked_mul(size))
            .ok_or_else(|| {
                ApiError::invalid(vec![Violation {
                    field: "page".into(),
                    code: "out_of_range",
                }])
            })?;
        Ok((start, size))
    }
}

/// A bounded octet stream for uploads. Consumers must propagate body read failures.
pub struct Upload(pub Body);
impl<S: Send + Sync> FromRequest<S> for Upload {
    type Rejection = ApiError;
    async fn from_request(req: Request, _: &S) -> ApiResult<Self> {
        if req
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            != Some("application/octet-stream")
        {
            return Err(ApiError::status(
                axum::http::StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ));
        }
        Ok(Self(req.into_body()))
    }
}
