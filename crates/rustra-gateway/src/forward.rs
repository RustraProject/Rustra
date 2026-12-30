use crate::{Gateway, Route, headers};
use axum::{
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{self, StatusCode as Code, header},
    response::Response,
};
use rustra_http_client::{CancellationToken, Error};
use rustra_resilience::Deadline;
use tokio::time::{Instant, sleep_until};

type Exchange = Result<http::Response<Bytes>, Error>;

fn retryable(outcome: &Exchange) -> bool {
    match outcome {
        Err(Error::Timeout | Error::Unavailable) => true,
        Ok(r) => {
            matches!(
                r.status(),
                Code::BAD_GATEWAY | Code::SERVICE_UNAVAILABLE | Code::GATEWAY_TIMEOUT
            ) && !r.headers().contains_key(header::RETRY_AFTER)
        }
        _ => false,
    }
}

fn downstream(outcome: Exchange) -> Result<Response, Code> {
    match outcome {
        Err(Error::Timeout) => Err(Code::GATEWAY_TIMEOUT),
        Err(Error::Cancelled) => Err(Code::REQUEST_TIMEOUT),
        Err(_) => Err(Code::BAD_GATEWAY),
        Ok(r) if r.status().is_informational() => Err(Code::BAD_GATEWAY),
        Ok(r) => {
            let (parts, body) = r.into_parts();
            let mut response = Response::new(Body::from(body));
            *response.status_mut() = parts.status;
            *response.headers_mut() = headers::response(&parts.headers);
            Ok(response)
        }
    }
}

impl Gateway {
    pub(super) async fn forward(
        &self,
        request: Request,
        route: &Route,
        deadline: Deadline,
        cancel: &CancellationToken,
    ) -> Result<Response, Code> {
        // Queue before extracting the body. A slot covers the entire request,
        // including retry waits, so retries cannot grow a second unbounded queue.
        let _permit = self
            .0
            .gate
            .enter()
            .await
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let (parts, body) = request.into_parts();
        let (headers, replay) = headers::request(route, &parts.headers, parts.extensions.get())?;
        let mut target = route.upstream_path.clone();
        if let Some(query) = parts.uri.query() {
            if query.len() > 8192 {
                return Err(Code::URI_TOO_LONG);
            }
            target.push('?');
            target.push_str(query);
        }
        let limit = self.0.config.limits.request();
        if parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n > limit as u64)
        {
            return Err(Code::PAYLOAD_TOO_LARGE);
        }
        let body = to_bytes(body, limit)
            .await
            .map_err(|_| Code::PAYLOAD_TOO_LARGE)?;
        let mut offset = None;
        let mut peer = self.select(&mut offset).ok_or(Code::SERVICE_UNAVAILABLE)?;
        for used in 1..=self.0.config.budget.attempts() {
            if Instant::now() >= deadline.end() {
                return Err(Code::GATEWAY_TIMEOUT);
            }
            let (server, trial) = peer;
            let mut outbound = http::Request::builder()
                .method(route.method.clone())
                .uri(&target)
                .body(body.clone())
                .map_err(|_| Code::BAD_REQUEST)?;
            *outbound.headers_mut() = headers.clone();
            let result = server
                .client
                .send(outbound, deadline.attempt_end(), cancel)
                .await;
            if matches!(result, Err(Error::Cancelled)) {
                return Err(Code::REQUEST_TIMEOUT);
            }
            let success = result
                .as_ref()
                .is_ok_and(|r| !r.status().is_server_error() && !r.status().is_informational());
            trial.finish(success);
            let retry = replay && retryable(&result);
            tracing::debug!(attempt = used, success, retry, "gateway exchange");
            let Some(when) = deadline.retry_at(used).filter(|_| retry) else {
                return downstream(result);
            };
            if when > Instant::now() {
                sleep_until(when).await;
            }
            let Some(next) = self.select(&mut offset) else {
                return downstream(result);
            };
            peer = next;
        }
        Err(Code::BAD_GATEWAY)
    }
}
