//! NATS JetStream with a durable pull consumer and confirmed acknowledgements.
use super::{bounded, unavailable};
pub use async_nats as driver;
use driver::jetstream::{
    self,
    consumer::{self, PullConsumer},
    stream,
};
use futures_util::StreamExt;
use rustra_events::{Consumer, Error, MAX_BYTES, Publisher, async_trait};
use std::time::Duration;

pub struct JetStream {
    context: jetstream::Context,
    subject: String,
    consumer: PullConsumer,
    pending: Option<jetstream::Message>,
}

impl JetStream {
    pub async fn connect(
        url: &str,
        stream: &str,
        subject: &str,
        durable: &str,
    ) -> Result<Self, Error> {
        let client = bounded(async {
            driver::ConnectOptions::new()
                .max_reconnects(3)
                .connect(url)
                .await
                .map_err(unavailable)
        })
        .await?;
        Self::from_client(client, stream, subject, durable).await
    }

    /// Bootstrap a file-backed stream with a bounded backlog and one unacked message.
    pub async fn from_client(
        client: driver::Client,
        stream: &str,
        subject: &str,
        durable: &str,
    ) -> Result<Self, Error> {
        if [stream, subject, durable]
            .iter()
            .any(|name| !rustra_events::valid_name(name))
            || stream.contains('.')
            || durable.contains('.')
            || subject.split('.').any(str::is_empty)
        {
            return Err(Error::Invalid);
        }
        bounded(async {
            let context = jetstream::new(client);
            let channel = context
                .get_or_create_stream(stream::Config {
                    name: stream.into(),
                    subjects: vec![subject.into()],
                    retention: stream::RetentionPolicy::WorkQueue,
                    max_messages: 10000,
                    max_bytes: 256 * 1024 * 1024,
                    discard: stream::DiscardPolicy::New,
                    storage: stream::StorageType::File,
                    ..Default::default()
                })
                .await
                .map_err(unavailable)?;
            let config = &channel.cached_info().config;
            if config.storage != stream::StorageType::File
                || config.retention != stream::RetentionPolicy::WorkQueue
                || config.discard != stream::DiscardPolicy::New
                || config.max_messages <= 0
                || config.max_bytes <= 0
                || config.subjects.as_slice() != [subject]
            {
                return Err(Error::Invalid);
            }
            let consumer: PullConsumer = channel
                .get_or_create_consumer(
                    durable,
                    consumer::pull::Config {
                        durable_name: Some(durable.into()),
                        filter_subject: subject.into(),
                        ack_policy: consumer::AckPolicy::Explicit,
                        ack_wait: Duration::from_secs(5),
                        max_ack_pending: 1,
                        ..Default::default()
                    },
                )
                .await
                .map_err(unavailable)?;
            let cfg = &consumer.cached_info().config;
            if cfg.ack_policy != consumer::AckPolicy::Explicit
                || cfg.filter_subject != subject
                || cfg.max_ack_pending != 1
            {
                return Err(Error::Invalid);
            }
            Ok(Self {
                context,
                subject: subject.into(),
                consumer,
                pending: None,
            })
        })
        .await
    }
    pub fn context(&self) -> &jetstream::Context {
        &self.context
    }
}

#[async_trait]
impl Publisher for JetStream {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error> {
        if body.len() > MAX_BYTES {
            return Err(Error::Invalid);
        }
        bounded(async {
            self.context
                .publish(self.subject.clone(), body.to_vec().into())
                .await
                .map_err(unavailable)?
                .await
                .map_err(unavailable)?;
            Ok(())
        })
        .await
    }
}

#[async_trait]
impl Consumer for JetStream {
    async fn receive(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.pending.is_some() {
            return Err(Error::Pending);
        }
        bounded(async {
            let mut messages = self
                .consumer
                .fetch()
                .max_messages(1)
                .expires(Duration::from_millis(500))
                .messages()
                .await
                .map_err(unavailable)?;
            self.pending = messages.next().await.transpose().map_err(unavailable)?;
            Ok(self
                .pending
                .as_ref()
                .map(|message| message.payload.to_vec()))
        })
        .await
    }
    async fn ack(&mut self) -> Result<(), Error> {
        let msg = self.pending.as_ref().ok_or(Error::Pending)?;
        bounded(async { msg.double_ack().await.map_err(unavailable) }).await?;
        self.pending = None;
        Ok(())
    }
}
