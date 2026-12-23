//! Optional HTTP, PostgreSQL and lifecycle observability for Rustra.
#[cfg(feature = "security")]
pub mod actuator;
pub mod health;
pub mod logging;
pub mod metrics;
pub mod otlp;
pub mod tracing;

use metrics::Metrics;
use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::trace::{SdkTracer, SdkTracerProvider};
use rustra_core::{Plugin, PluginError, async_trait};
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid telemetry configuration")]
    Config,
    #[error("OTLP export requires an active Tokio runtime")]
    Runtime,
    #[error("Prometheus metric registration failed")]
    Metrics(#[from] prometheus::Error),
}

struct Inner {
    service: String,
    tracer: SdkTracer,
    metrics: Metrics,
    worker: Mutex<Option<otlp::Worker>>,
    stopped: OnceCell<bool>,
}

/// One independent tracer, registry and optional export task per service.
#[derive(Clone)]
pub struct Telemetry(Arc<Inner>);

impl Telemetry {
    pub fn new(service: &str, export: Option<otlp::Export>) -> Result<Self, Error> {
        if service.is_empty()
            || service.len() > 64
            || !service
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(Error::Config);
        }
        let metrics = Metrics::new(service)?;
        let mut provider = SdkTracerProvider::builder();
        let worker = if let Some(export) = export {
            let (processor, worker) = export.start(service, metrics.clone())?;
            provider = provider.with_span_processor(processor);
            Some(worker)
        } else {
            None
        };
        let tracer = provider.build().tracer("rustra");
        Ok(Self(Arc::new(Inner {
            service: service.into(),
            tracer,
            metrics,
            worker: Mutex::new(worker),
            stopped: OnceCell::new(),
        })))
    }
    pub fn metrics(&self) -> &Metrics {
        &self.0.metrics
    }

    /// Finish once after all request tasks have stopped. False indicates an export failure or timeout.
    pub async fn shutdown(&self) -> bool {
        *self
            .0
            .stopped
            .get_or_init(|| async {
                let worker = self.0.worker.lock().await.take();
                match worker {
                    Some(worker) => worker.finish().await,
                    None => true,
                }
            })
            .await
    }
}

#[async_trait]
impl Plugin for Telemetry {
    fn name(&self) -> &'static str {
        "rustra-observability"
    }
    async fn start(&mut self) -> Result<(), PluginError> {
        ::tracing::info!(target:"rustra::operations",service=%self.0.service,event="starting");
        Ok(())
    }
    async fn stop(&mut self) {
        let flushed = self.shutdown().await;
        ::tracing::info!(target:"rustra::operations",service=%self.0.service,event="shutdown",flushed,dropped=self.metrics().dropped());
    }
}
