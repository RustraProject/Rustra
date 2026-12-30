//! HTTP routing and graceful shutdown.
pub use axum::{Router, routing};
pub use axum::{extract, http, middleware, response};
pub use tokio;
mod routes;
pub use routes::{RouteError, Routes, encode_segment};
use std::{io, time::Duration};
use tokio::net::{TcpListener, ToSocketAddrs};
#[cfg(feature = "host")]
mod host;
mod server;
#[cfg(feature = "host")]
pub use host::Host;
#[cfg(feature = "host")]
pub use rustra_config as config;
#[cfg(feature = "host")]
pub use rustra_context as context;

/// A collection of routes that can be served directly or merged into Axum.
///
/// ```
/// use rustra_web::{App, routing::get};
/// let router = App::new().route("/", get(|| async { "home" })).into_router();
/// ```
#[derive(Clone, Default)]
#[must_use]
pub struct App {
    router: Router,
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn route(mut self, path: &str, method: routing::MethodRouter) -> Self {
        self.router = self.router.route(path, method);
        self
    }

    pub fn merge(mut self, router: Router) -> Self {
        self.router = self.router.merge(router);
        self
    }

    pub fn into_router(self) -> Router {
        self.router
    }

    pub async fn serve(self, address: impl ToSocketAddrs) -> io::Result<()> {
        let listener = TcpListener::bind(address).await?;
        self.serve_on(listener, async {
            if let Err(e) = tokio::signal::ctrl_c().await {
                eprintln!("Cannot wait for shutdown signal: {e}");
            }
        })
        .await
    }

    pub async fn serve_on(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()>,
    ) -> io::Result<()> {
        self.serve_until(listener, shutdown, Duration::from_secs(30))
            .await
    }

    /// Stop accepting connections, drain requests, then cancel remaining connections.
    pub async fn serve_until(
        self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()>,
        grace: Duration,
    ) -> io::Result<()> {
        server::run(self.router, listener, shutdown, grace, || {}).await
    }
}
