//! The Rustra entry point. Disable default features for the runtime-independent core.
#[cfg(feature = "kafka")]
pub use rustra_brokers::kafka;
#[cfg(feature = "nats")]
pub use rustra_brokers::nats;
#[cfg(feature = "rabbitmq")]
pub use rustra_brokers::rabbitmq;
#[cfg(feature = "cache")]
pub use rustra_cache as cache;
#[cfg(feature = "redis")]
pub use rustra_cache::redis;
pub use rustra_core as core;
#[cfg(feature = "di")]
pub use rustra_di as di;
#[cfg(feature = "validation")]
pub use rustra_error as error;
#[cfg(feature = "events")]
pub use rustra_events as events;
#[cfg(feature = "macros")]
pub use rustra_macros::{Configuration, Inject, controller, main, routes, service};
#[cfg(feature = "orm")]
pub use rustra_macros::{Entity, query, transactional};
#[cfg(feature = "observability")]
pub use rustra_observability as observability;
#[cfg(feature = "openapi")]
pub use rustra_openapi as openapi;
#[cfg(feature = "outbox")]
pub use rustra_outbox as outbox;
#[cfg(feature = "realtime")]
pub use rustra_realtime as realtime;
#[cfg(feature = "graphql")]
pub use rustra_realtime::graphql;
#[cfg(feature = "grpc")]
pub use rustra_realtime::grpc;
#[cfg(feature = "sse")]
pub use rustra_realtime::sse;
#[cfg(feature = "websocket")]
pub use rustra_realtime::websocket;
#[cfg(feature = "security")]
pub use rustra_security as security;
#[cfg(feature = "postgres")]
pub use rustra_sqlx as postgres;
#[cfg(any(
    feature = "sqlite",
    feature = "mysql",
    feature = "mongodb",
    feature = "search"
))]
pub use rustra_storage::Error as StorageError;
#[cfg(feature = "mongodb")]
pub use rustra_storage::mongodb;
#[cfg(feature = "mysql")]
pub use rustra_storage::mysql;
#[cfg(feature = "search")]
pub use rustra_storage::search;
#[cfg(feature = "sqlite")]
pub use rustra_storage::sqlite;
#[cfg(feature = "validation")]
pub use rustra_validation as validation;
#[cfg(feature = "web")]
pub use rustra_web as web;
#[cfg(feature = "web")]
pub use rustra_web::{config, context};

/// Common types for explicit applications.
pub mod prelude {
    #[cfg(feature = "validation")]
    pub use rustra_error::{ApiError, ApiResult, Created, NoContent};
    #[cfg(all(feature = "macros", feature = "validation"))]
    pub use rustra_macros::{ApiError, Validate};
    #[cfg(feature = "macros")]
    pub use rustra_macros::{Configuration, Inject, controller, routes, service};
    #[cfg(feature = "validation")]
    pub use rustra_validation::{Form, Json, Pagination, Query, Validate, Validated};
    #[cfg(feature = "web")]
    pub use rustra_web::{
        App,
        routing::{delete, get, patch, post, put},
    };
    #[cfg(feature = "web")]
    pub use rustra_web::{Routes, extract::Path};
}
