//! Explicit Kafka partition assignment with an application-owned durable next offset.
use super::{bounded, unavailable};
use driver::{
    consumer::{AutoOffsetReset, Consumer as KafkaConsumer},
    producer::{Acks, Producer, ProducerRecord},
};
pub use krafka as driver;
use rustra_events::{Checkpoint, Consumer, Error, MAX_BYTES, Publisher, async_trait};
use std::time::Duration;

/// Bound topic and partition. Consumer group commits are deliberately disabled.
pub struct PartitionClient {
    pub producer: Producer,
    pub consumer: KafkaConsumer,
    pub topic: String,
    pub partition: i32,
}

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
            let servers = brokers.join(",");
            let producer = Producer::builder()
                .bootstrap_servers(servers.clone())
                .acks(Acks::All)
                .request_timeout(Duration::from_secs(3))
                .delivery_timeout(Duration::from_secs(6))
                .max_request_size(4 * 1024 * 1024)
                .build()
                .await
                .map_err(unavailable)?;
            let consumer = KafkaConsumer::builder()
                .bootstrap_servers(servers)
                .enable_auto_commit(false)
                .auto_offset_reset(AutoOffsetReset::None)
                .initial_offsets([((topic.to_owned(), partition), 0)].into())
                .max_poll_records(1)
                .max_partition_fetch_bytes(1024 * 1024)
                .fetch_max_bytes(4 * 1024 * 1024)
                .fetch_max_wait(Duration::from_millis(300))
                .request_timeout(Duration::from_secs(3))
                .build()
                .await
                .map_err(unavailable)?;
            consumer
                .assign(topic, vec![partition])
                .await
                .map_err(unavailable)?;
            Ok(PartitionClient {
                producer,
                consumer,
                topic: topic.to_owned(),
                partition,
            })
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
        let record = ProducerRecord::new(&self.client.topic, body.to_vec())
            .with_partition(self.client.partition);
        bounded(async {
            let metadata = self
                .client
                .producer
                .send_record(record)
                .await
                .map_err(unavailable)?;
            if metadata.offset < 0
                || metadata.partition != self.client.partition
                || metadata.topic != self.client.topic
            {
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
            // The durable checkpoint wins over any speculative driver read-ahead.
            let client = &self.client;
            client
                .consumer
                .seek(&client.topic, client.partition, current)
                .await
                .map_err(unavailable)?;
            let records = client
                .consumer
                .poll(Duration::from_millis(600))
                .await
                .map_err(unavailable)?;
            let Some(first) = records.into_iter().next() else {
                return Ok(None);
            };
            // This adapter requires a non-compacted topic. Never silently skip a gap.
            if first.offset != current
                || first.topic != client.topic
                || first.partition != client.partition
            {
                return Err(Error::Checkpoint);
            }
            self.pending = Some((current, current.checked_add(1).ok_or(Error::Checkpoint)?));
            Ok(Some(first.value.unwrap_or_default().to_vec()))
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
