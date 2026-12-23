//! Explicit Kafka partition assignment with an application-owned durable next offset.
use super::{bounded, unavailable};
use driver::{
    BackoffConfig,
    client::{
        ClientBuilder,
        partition::{Compression, PartitionClient, UnknownTopicHandling},
    },
    record::Record,
};
pub use rskafka as driver;
use rustra_events::{Checkpoint, Consumer, Error, MAX_BYTES, Publisher, async_trait};
use std::time::Duration;

pub struct Partition<C> {
    client: PartitionClient,
    checkpoint: C,
    pending: Option<(i64, i64)>,
}

impl<C: Checkpoint> Partition<C> {
    pub async fn connect(
        brokers: Vec<String>,
        topic: &str,
        partition: i32,
        checkpoint: C,
    ) -> Result<Self, Error> {
        if brokers.is_empty()
            || partition < 0
            || !rustra_events::valid_name(topic)
            || topic.contains(':')
            || matches!(topic, "." | "..")
        {
            return Err(Error::Invalid);
        }
        let client = bounded(async {
            let client = ClientBuilder::new(brokers)
                .max_message_size(4 * 1024 * 1024)
                .backoff_config(BackoffConfig {
                    deadline: Some(Duration::from_secs(3)),
                    ..Default::default()
                })
                .build()
                .await
                .map_err(unavailable)?;
            client
                .partition_client(topic, partition, UnknownTopicHandling::Error)
                .await
                .map_err(unavailable)
        })
        .await?;
        Ok(Self::from_client(client, checkpoint))
    }
    pub fn from_client(client: PartitionClient, checkpoint: C) -> Self {
        Self {
            client,
            checkpoint,
            pending: None,
        }
    }
    pub fn client(&self) -> &PartitionClient {
        &self.client
    }
}

#[async_trait]
impl<C: Checkpoint> Publisher for Partition<C> {
    async fn publish(&mut self, body: &[u8]) -> Result<(), Error> {
        if body.len() > MAX_BYTES {
            return Err(Error::Invalid);
        }
        let record = Record {
            key: None,
            value: Some(body.to_vec()),
            headers: Default::default(),
            timestamp: chrono::Utc::now(),
        };
        bounded(async {
            let offsets = self
                .client
                .produce(vec![record], Compression::NoCompression)
                .await
                .map_err(unavailable)?;
            if offsets.len() != 1 || offsets[0] < 0 {
                return Err(Error::Unavailable);
            }
            Ok(())
        })
        .await
    }
}

#[async_trait]
impl<C: Checkpoint> Consumer for Partition<C> {
    async fn receive(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.pending.is_some() {
            return Err(Error::Pending);
        }
        bounded(async {
            let current = self.checkpoint.load().await?;
            if current < 0 {
                return Err(Error::Checkpoint);
            }
            let (records, _) = self
                .client
                .fetch_records(current, 1..1024 * 1024, 300)
                .await
                .map_err(unavailable)?;
            let Some(first) = records.into_iter().next() else {
                return Ok(None);
            };
            // This adapter requires a non-compacted topic. Never silently skip a gap.
            if first.offset != current {
                return Err(Error::Checkpoint);
            }
            self.pending = Some((current, current.checked_add(1).ok_or(Error::Checkpoint)?));
            Ok(Some(first.record.value.unwrap_or_default()))
        })
        .await
    }
    async fn ack(&mut self) -> Result<(), Error> {
        let (current, next) = self.pending.ok_or(Error::Pending)?;
        bounded(self.checkpoint.advance(current, next)).await?;
        self.pending = None;
        Ok(())
    }
}
