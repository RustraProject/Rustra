//! Wire contracts shared across producers and consumers.
pub use async_trait::async_trait;
pub use opentelemetry::{self, context::FutureExt};
use opentelemetry::{Context, propagation::TextMapPropagator, trace::TraceContextExt};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::HashMap, time::Duration};
use uuid::Uuid;

pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("invalid event or configuration")]
    Invalid,
    #[error("broker operation failed or timed out")]
    Unavailable,
    #[error("delivery is pending or acknowledgement is out of sequence")]
    Pending,
    #[error("offset checkpoint unavailable or changed")]
    Checkpoint,
}

pub fn valid_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    id: String,
    schema: String,
    version: u16,
    correlation: String,
    traceparent: Option<String>,
    payload: serde_json::Value,
}

impl std::fmt::Debug for Event {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Event")
            .field("id", &self.id)
            .field("schema", &self.schema)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl Event {
    /// Capture the current W3C trace without forwarding baggage or credentials.
    pub fn new(
        schema: &str,
        version: u16,
        correlation: &str,
        payload: &impl Serialize,
    ) -> Result<Self, Error> {
        let mut headers = HashMap::<String, String>::new();
        TraceContextPropagator::new().inject_context(&Context::current(), &mut headers);
        let value = Self {
            id: Uuid::new_v4().to_string(),
            schema: schema.into(),
            version,
            correlation: correlation.into(),
            traceparent: headers.remove("traceparent"),
            payload: serde_json::to_value(payload).map_err(|_| Error::Invalid)?,
        };
        value.encode()?;
        Ok(value)
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn schema(&self) -> &str {
        &self.schema
    }
    pub fn version(&self) -> u16 {
        self.version
    }
    pub fn correlation(&self) -> &str {
        &self.correlation
    }
    pub fn traceparent(&self) -> Option<&str> {
        self.traceparent.as_deref()
    }

    pub fn context(&self) -> Context {
        let mut headers = HashMap::<String, String>::new();
        if let Some(parent) = self.traceparent() {
            headers.insert("traceparent".into(), parent.into());
        }
        TraceContextPropagator::new().extract_with_context(&Context::new(), &headers)
    }

    fn validate(&self) -> Result<(), Error> {
        let id = Uuid::parse_str(&self.id).map_err(|_| Error::Invalid)?;
        if id.is_nil()
            || id.to_string() != self.id
            || !valid_name(&self.schema)
            || self.version == 0
            || !valid_name(&self.correlation)
            || self.traceparent().is_some_and(|p| {
                p.len() != 55
                    || !p.starts_with("00-")
                    || !self.context().span().span_context().is_valid()
            })
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| Error::Invalid)?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::Invalid);
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Invalid);
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
        value.validate()?;
        Ok(value)
    }

    pub fn read<T: DeserializeOwned>(&self, schema: &str, version: u16) -> Result<T, Error> {
        if self.schema != schema || self.version != version {
            return Err(Error::Invalid);
        }
        T::deserialize(&self.payload).map_err(|_| Error::Invalid)
    }
}

/// A successful return requires the broker's publish confirmation.
#[async_trait]
pub trait Publisher: Send {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error>;
}

/// Pull one delivery. Acknowledge only after the outcome is durable.
/// Drop the consumer to relinquish an unsettled delivery.
#[async_trait]
pub trait Consumer: Send {
    async fn receive(&mut self) -> Result<Option<Vec<u8>>, Error>;
    async fn ack(&mut self) -> Result<(), Error>;
}

/// Durable next offset for an explicitly assigned Kafka partition.
#[async_trait]
pub trait Checkpoint: Send + Sync {
    async fn load(&self) -> Result<i64, Error>;
    async fn advance(&self, current: i64, next: i64) -> Result<(), Error>;
}

/// Bounded exponential backoff with equal jitter. Attempt numbers start at one.
#[derive(Clone, Copy, Debug)]
pub struct Retry {
    attempts: u16,
    base: u64,
    cap: u64,
}

impl Retry {
    pub fn new(attempts: u16, base: Duration, cap: Duration) -> Result<Self, Error> {
        if !(1..=32).contains(&attempts)
            || base.as_millis() == 0
            || base > cap
            || cap > Duration::from_secs(60)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            attempts,
            base: base.as_millis() as u64,
            cap: cap.as_millis() as u64,
        })
    }
    pub fn attempts(self) -> u16 {
        self.attempts
    }
    pub fn delay(self, attempt: u16) -> Duration {
        let ceiling = (self.base << attempt.saturating_sub(1).min(31)).min(self.cap);
        Duration::from_millis(rand::random_range(ceiling.div_ceil(2)..=ceiling))
    }
}
