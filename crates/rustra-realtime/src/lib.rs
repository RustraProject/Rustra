//! A bounded tenant room service shared by HTTP and optional real-time transports.
//! Use one Gateway per listener. Its shutdown is terminal.
mod domain;
#[cfg(feature = "graphql")]
pub mod graphql;
#[cfg(feature = "grpc")]
pub mod grpc;
mod http;
mod server;
#[cfg(feature = "sse")]
pub mod sse;
#[cfg(test)]
mod tests;
#[cfg(feature = "websocket")]
pub mod websocket;

pub use domain::{
    Caller, Error, Event, HISTORY, MAX_SUBSCRIBERS, MAX_TEXT, QUEUE, Rooms, Subscription,
};
use rustra_observability::Telemetry;
use rustra_security::oauth2::Authority;
use tokio_util::task::TaskTracker;

/// The same verified bearer identity and W3C trace boundary apply on every route.
#[derive(Clone)]
pub struct Gateway {
    rooms: Rooms,
    authority: Authority,
    telemetry: Telemetry,
    tasks: TaskTracker,
    #[cfg(feature = "graphql")]
    author_batches: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Gateway {
    pub fn new(rooms: Rooms, authority: Authority, telemetry: Telemetry) -> Self {
        Self {
            rooms,
            authority,
            telemetry,
            tasks: TaskTracker::new(),
            #[cfg(feature = "graphql")]
            author_batches: Default::default(),
        }
    }
    /// For embedding in another Axum server. The host must shut down Rooms before draining.
    pub fn router(&self) -> axum::Router {
        http::router(self.clone())
    }
    /// Number of tracked upgrades and HTTP/2 tasks on the built-in listener.
    pub fn tasks(&self) -> usize {
        self.tasks.len()
    }
}
