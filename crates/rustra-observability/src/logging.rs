//! Explicit JSON subscriber. Applications already using tracing can keep their subscriber.
use tracing_subscriber::{filter::Targets, fmt, layer::SubscriberExt};

/// Write framework access and lifecycle events as JSON lines. No global installation.
pub fn json<W>(writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> fmt::MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::registry()
        .with(
            Targets::new()
                .with_target("rustra::operations", tracing::Level::INFO)
                .with_target("rustra_error", tracing::Level::ERROR),
        )
        .with(
            fmt::layer()
                .json()
                .with_current_span(false)
                .with_span_list(false)
                .with_writer(writer),
        )
}
