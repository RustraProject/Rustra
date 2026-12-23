#[cfg(feature = "events")]
pub fn sample() -> Result<Vec<u8>, framework::events::Error> {
    framework::events::Event::new("order.created", 1, "request-42", &42)?.encode()
}

#[cfg(feature = "kafka")]
pub use framework::kafka::Partition;
#[cfg(feature = "nats")]
pub use framework::nats::JetStream;
#[cfg(feature = "outbox")]
pub use framework::outbox::{Handler, Store};
#[cfg(feature = "rabbitmq")]
pub use framework::rabbitmq::Rabbit;
