//! A bounded HTTP/1 adapter. One invocation is exactly one transport attempt.
pub use bytes::Bytes;
pub use http;
use http::{Request, Response, header};
use rustra_discovery::Endpoint;
#[cfg(feature = "telemetry")]
use rustra_observability::Telemetry;
use tokio::time::{Instant, timeout_at};
pub use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid endpoint, request target or limits")]
    Invalid,
    #[error("HTTP body exceeds its limit")]
    Limit,
    #[error("HTTP exchange timed out")]
    Timeout,
    #[error("HTTP exchange cancelled")]
    Cancelled,
    #[error("upstream transport unavailable")]
    Unavailable,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    request: usize,
    response: usize,
}
impl Limits {
    pub fn new(request: usize, response: usize) -> Result<Self, Error> {
        if [request, response]
            .iter()
            .any(|&v| !(1..=16 * 1024 * 1024).contains(&v))
        {
            return Err(Error::Invalid);
        }
        Ok(Self { request, response })
    }
    pub fn request(self) -> usize {
        self.request
    }
    pub fn response(self) -> usize {
        self.response
    }
}

#[derive(Clone)]
pub struct Client {
    inner: reqwest::Client,
    endpoint: Endpoint,
    limits: Limits,
    #[cfg(feature = "telemetry")]
    telemetry: Option<Telemetry>,
}

impl Client {
    /// Pin DNS to the discovered socket while retaining the configured TLS name.
    pub fn new(endpoint: Endpoint, limits: Limits) -> Result<Self, Error> {
        let origin = endpoint.origin();
        let mut builder = reqwest::Client::builder()
            .http1_only()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .pool_max_idle_per_host(8);
        if let Some(domain) = origin.domain() {
            builder = builder.resolve(domain, endpoint.address());
        }
        let inner = builder.build().map_err(|_| Error::Invalid)?;
        Ok(Self {
            inner,
            endpoint,
            limits,
            #[cfg(feature = "telemetry")]
            telemetry: None,
        })
    }
    #[cfg(feature = "telemetry")]
    #[must_use]
    pub fn observed(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Absolute deadline applies through the last body chunk. Drop or cancel
    /// the future to release work. No detached request task is spawned here.
    pub async fn send(
        &self,
        request: Request<Bytes>,
        end: Instant,
        cancel: &CancellationToken,
    ) -> Result<Response<Bytes>, Error> {
        if end <= Instant::now() {
            return Err(Error::Timeout);
        }
        tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(Error::Cancelled),
            result=timeout_at(end,self.exchange(request))=>result.map_err(|_|Error::Timeout)?,
        }
    }

    async fn exchange(&self, request: Request<Bytes>) -> Result<Response<Bytes>, Error> {
        let (mut parts, body) = request.into_parts();
        if body.len() > self.limits.request {
            return Err(Error::Limit);
        }
        let uri = parts.uri;
        if uri.scheme().is_some()
            || uri.authority().is_some()
            || !uri.path().starts_with('/')
            || uri.path().starts_with("//")
            || uri.path().contains('\\')
            || parts.method == http::Method::CONNECT
        {
            return Err(Error::Invalid);
        }
        let mut url = self.endpoint.origin().clone();
        url.set_path(uri.path());
        url.set_query(uri.query());
        for h in [
            header::HOST,
            header::CONNECTION,
            header::CONTENT_LENGTH,
            header::TRANSFER_ENCODING,
            header::UPGRADE,
            header::TE,
            header::TRAILER,
            header::PROXY_AUTHORIZATION,
            header::EXPECT,
        ] {
            parts.headers.remove(h);
        }
        let out = self
            .inner
            .request(parts.method, url)
            .headers(parts.headers)
            .body(body);
        #[cfg(feature = "telemetry")]
        let received = match &self.telemetry {
            Some(obs) => obs.send(out).await,
            None => out.send().await,
        };
        #[cfg(not(feature = "telemetry"))]
        let received = out.send().await;
        let mut incoming = received.map_err(classify)?;
        if incoming
            .content_length()
            .is_some_and(|n| n > self.limits.response as u64)
        {
            return Err(Error::Limit);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = incoming.chunk().await.map_err(classify)? {
            if chunk.len() > self.limits.response - bytes.len() {
                return Err(Error::Limit);
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut response = Response::new(Bytes::from(bytes));
        *response.status_mut() = incoming.status();
        *response.headers_mut() = std::mem::take(incoming.headers_mut());
        Ok(response)
    }
}
fn classify(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[tokio::test]
    async fn reject_untrusted_target_and_cancel_before_io() {
        let endpoint = rustra_discovery::Discovery::hosts(&["http://127.0.0.1:8080"])
            .unwrap()
            .discover()
            .await
            .unwrap()
            .remove(0);
        let c = Client::new(endpoint, Limits::new(1, 1).unwrap()).unwrap();
        let token = CancellationToken::new();
        let deadline = Instant::now() + Duration::from_secs(2);
        for path in ["http://untrusted.test/", "//untrusted.test/path"] {
            let r = Request::get(path).body(Bytes::new()).unwrap();
            assert_eq!(
                c.send(r, deadline, &token).await.unwrap_err(),
                Error::Invalid
            );
        }
        assert_eq!(
            c.send(Request::new(Bytes::from_static(b"ab")), deadline, &token)
                .await
                .unwrap_err(),
            Error::Limit
        );
        assert_eq!(
            c.send(Request::new(Bytes::new()), Instant::now(), &token)
                .await
                .unwrap_err(),
            Error::Timeout
        );
        token.cancel();
        assert_eq!(
            c.send(Request::new(Bytes::new()), deadline, &token)
                .await
                .unwrap_err(),
            Error::Cancelled
        );
    }
}
