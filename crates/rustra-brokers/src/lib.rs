//! Explicit single-delivery transports. Reopen after timeout or interrupted settlement.
#[cfg(feature = "kafka")]
pub mod kafka;
#[cfg(feature = "nats")]
pub mod nats;
#[cfg(feature = "rabbitmq")]
pub mod rabbitmq;
#[cfg(any(feature = "nats", feature = "rabbitmq", feature = "kafka"))]
async fn bounded<T>(
    work: impl Future<Output = Result<T, rustra_events::Error>>,
) -> Result<T, rustra_events::Error> {
    tokio::time::timeout(std::time::Duration::from_secs(8), work)
        .await
        .map_err(|_| rustra_events::Error::Unavailable)?
}
#[cfg(any(feature = "nats", feature = "rabbitmq", feature = "kafka"))]
fn unavailable<T>(_: T) -> rustra_events::Error {
    rustra_events::Error::Unavailable
}
