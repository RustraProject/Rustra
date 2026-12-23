//! Persistent AMQP 0-9-1 messages with mandatory routing and publisher confirms.
use super::{bounded, unavailable};
pub use amqprs as driver;
use driver::{
    Ack, BasicProperties, Cancel, CloseChannel, FieldValue, Nack, Return,
    callbacks::ChannelCallback,
    channel::{
        BasicAckArguments, BasicGetArguments, BasicPublishArguments, Channel,
        ConfirmSelectArguments, QueueDeclareArguments,
    },
    connection::{Connection, OpenConnectionArguments},
};
use rustra_events::{Consumer, Error, MAX_BYTES, Publisher, async_trait};
use tokio::sync::oneshot;

struct Confirmation(Option<oneshot::Sender<bool>>);
impl Confirmation {
    fn settle(&mut self, accepted: bool) {
        if let Some(tx) = self.0.take() {
            let _ = tx.send(accepted);
        }
    }
}

#[async_trait]
impl ChannelCallback for Confirmation {
    async fn close(&mut self, _: &Channel, _: CloseChannel) -> Result<(), driver::error::Error> {
        self.settle(false);
        Ok(())
    }
    async fn cancel(&mut self, _: &Channel, _: Cancel) -> Result<(), driver::error::Error> {
        Ok(())
    }
    async fn flow(&mut self, _: &Channel, active: bool) -> Result<bool, driver::error::Error> {
        Ok(active)
    }
    async fn publish_ack(&mut self, _: &Channel, _: Ack) {
        self.settle(true);
    }
    async fn publish_nack(&mut self, _: &Channel, _: Nack) {
        self.settle(false);
    }
    async fn publish_return(&mut self, _: &Channel, _: Return, _: BasicProperties, _: Vec<u8>) {
        self.settle(false);
    }
}

pub struct Rabbit {
    connection: Connection,
    receiver: Channel,
    queue: String,
    pending: Option<u64>,
}

impl Rabbit {
    pub async fn connect(options: &OpenConnectionArguments, queue: &str) -> Result<Self, Error> {
        let connection =
            bounded(async { Connection::open(options).await.map_err(unavailable) }).await?;
        Self::from_connection(connection, queue).await
    }
    pub async fn from_connection(connection: Connection, queue: &str) -> Result<Self, Error> {
        if !rustra_events::valid_name(queue) || queue.starts_with("amq.") {
            return Err(Error::Invalid);
        }
        bounded(async {
            let receiver = connection.open_channel(None).await.map_err(unavailable)?;
            let mut args = QueueDeclareArguments::durable_client_named(queue);
            let mut fields = driver::FieldTable::new();
            fields.insert(
                "x-max-length".try_into().map_err(unavailable)?,
                FieldValue::I(10000),
            );
            fields.insert(
                "x-overflow".try_into().map_err(unavailable)?,
                FieldValue::S("reject-publish".try_into().map_err(unavailable)?),
            );
            receiver
                .queue_declare(args.arguments(fields).finish())
                .await
                .map_err(unavailable)?;
            Ok(Self {
                connection,
                receiver,
                queue: queue.into(),
                pending: None,
            })
        })
        .await
    }
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
}

#[async_trait]
impl Publisher for Rabbit {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error> {
        if body.len() > MAX_BYTES {
            return Err(Error::Invalid);
        }
        bounded(async {
            // A late confirm can never settle another attempt on a different channel.
            let channel = self
                .connection
                .open_channel(None)
                .await
                .map_err(unavailable)?;
            let (tx, rx) = oneshot::channel();
            channel
                .register_callback(Confirmation(Some(tx)))
                .await
                .map_err(unavailable)?;
            channel
                .confirm_select(ConfirmSelectArguments::default())
                .await
                .map_err(unavailable)?;
            let mut properties = BasicProperties::default();
            properties.with_delivery_mode(driver::DELIVERY_MODE_PERSISTENT);
            let mut args = BasicPublishArguments::new("", &self.queue);
            args.mandatory = true;
            channel
                .basic_publish(properties, body.to_vec(), args)
                .await
                .map_err(unavailable)?;
            let confirmed = rx.await.map_err(unavailable)?;
            channel.close().await.map_err(unavailable)?;
            if confirmed {
                Ok(())
            } else {
                Err(Error::Unavailable)
            }
        })
        .await
    }
}

#[async_trait]
impl Consumer for Rabbit {
    async fn receive(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.pending.is_some() {
            return Err(Error::Pending);
        }
        bounded(async {
            let response = self
                .receiver
                .basic_get(BasicGetArguments::new(&self.queue))
                .await
                .map_err(unavailable)?;
            Ok(response.map(|(delivery, _, bytes)| {
                self.pending = Some(delivery.delivery_tag());
                bytes
            }))
        })
        .await
    }
    async fn ack(&mut self) -> Result<(), Error> {
        let tag = self.pending.ok_or(Error::Pending)?;
        bounded(async {
            self.receiver
                .basic_ack(BasicAckArguments::new(tag, false))
                .await
                .map_err(unavailable)
        })
        .await?;
        self.pending = None;
        Ok(())
    }
}
