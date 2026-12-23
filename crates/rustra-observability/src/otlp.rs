//! OTLP/HTTP protobuf spans, with bounded admission, background sends and a shutdown deadline.
use crate::{Error, metrics::Metrics};
use opentelemetry::Context;
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::{
    Resource,
    error::OTelSdkResult,
    trace::{Span, SpanData, SpanExporter, SpanProcessor},
};
use std::time::Duration;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{sleep, timeout},
};

pub struct Export {
    pub endpoint: String,
    pub capacity: usize,
    pub request_timeout: Duration,
    pub flush_timeout: Duration,
}
impl Export {
    /// Supply the complete trusted endpoint including /v1/traces.
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            capacity: 256,
            request_timeout: Duration::from_secs(2),
            flush_timeout: Duration::from_secs(3),
        }
    }

    pub(crate) fn start(self, service: &str, metrics: Metrics) -> Result<(Queue, Worker), Error> {
        let url = reqwest::Url::parse(&self.endpoint).map_err(|_| Error::Config)?;
        if !(1..=65536).contains(&self.capacity)
            || [self.request_timeout, self.flush_timeout]
                .iter()
                .any(|d| d.is_zero() || *d > Duration::from_secs(60))
            || !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(Error::Config);
        }
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| Error::Runtime)?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(self.request_timeout)
            .build()
            .map_err(|_| Error::Config)?;
        let mut exporter = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_http_client(client)
            .with_endpoint(self.endpoint)
            .with_timeout(self.request_timeout)
            .build()
            .map_err(|_| Error::Config)?;
        exporter.set_resource(
            &Resource::builder_empty()
                .with_service_name(service.to_owned())
                .build(),
        );
        let (sender, rx) = mpsc::channel(self.capacity);
        let (stop, shutdown) = oneshot::channel();
        let task = runtime.spawn(drain(
            exporter,
            rx,
            shutdown,
            self.request_timeout,
            metrics.clone(),
        ));
        Ok((
            Queue { sender, metrics },
            Worker {
                task,
                stop,
                budget: self.flush_timeout,
            },
        ))
    }
}

pub(crate) struct Worker {
    task: JoinHandle<bool>,
    stop: oneshot::Sender<()>,
    budget: Duration,
}
impl Worker {
    pub(crate) async fn finish(mut self) -> bool {
        let _ = self.stop.send(());
        match timeout(self.budget, &mut self.task).await {
            Ok(joined) => joined.unwrap_or(false),
            Err(_) => {
                self.task.abort();
                let _ = self.task.await;
                false
            }
        }
    }
}

// One guard per accepted or attempted span. Cancellation accounts for both the batch and the queue.
struct Pending {
    span: Option<SpanData>,
    metrics: Metrics,
    delivered: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.metrics.pending.dec();
        if self.delivered {
            self.metrics.exported.inc();
        } else {
            self.metrics.dropped.inc();
        }
    }
}

#[derive(Debug)]
pub(crate) struct Queue {
    sender: mpsc::Sender<Pending>,
    metrics: Metrics,
}
impl SpanProcessor for Queue {
    fn on_start(&self, _: &mut Span, _: &Context) {}
    fn on_end(&self, span: SpanData) {
        self.metrics.pending.inc();
        let _ = self.sender.try_send(Pending {
            span: Some(span),
            metrics: self.metrics.clone(),
            delivered: false,
        });
    }
    // This adapter has no private batch. The async worker owns flushing and termination.
    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }
    fn shutdown_with_timeout(&self, _: Duration) -> OTelSdkResult {
        Ok(())
    }
}

async fn drain(
    mut exporter: opentelemetry_otlp::SpanExporter,
    mut rx: mpsc::Receiver<Pending>,
    mut stop: oneshot::Receiver<()>,
    request_timeout: Duration,
    metrics: Metrics,
) -> bool {
    let mut closing = false;
    let mut success = true;
    let mut batch = Vec::with_capacity(64);
    loop {
        tokio::select! {
            biased;
            _=&mut stop, if !closing => {closing=true;rx.close();continue;}
            count=rx.recv_many(&mut batch,64)=>if count==0 {break;}
        }
        let spans = batch.iter_mut().filter_map(|p| p.span.take()).collect();
        let sent = matches!(
            timeout(request_timeout, exporter.export(spans)).await,
            Ok(Ok(()))
        );
        for item in &mut batch {
            item.delivered = sent;
        }
        batch.clear();
        if !sent {
            success = false;
            metrics.failures.inc();
            // Count failures without emitting a log per span. Limit failed sends to one batch per second.
            if !closing {
                tokio::select! {
                    _=&mut stop=>{closing=true;rx.close();}
                    _=sleep(Duration::from_secs(1))=>{}
                }
            } else {
                break;
            }
        }
    }
    exporter.shutdown().is_ok() && success
}
