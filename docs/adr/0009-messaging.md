# ADR 0009 – Confirmed publication and transactional receipt

Accepted for P13.

## Context

The P07 example demonstrates atomic inserts. Its two-column table is local to that example and cannot reconstruct a versioned event or track a publish attempt. PostgreSQL and the three brokers have independent commit points. A process can die on either side of a confirmation.

## Decision

Keep the wire format and object-safe traits in `rustra-events`. Put the database worker and handler interface in `rustra-outbox`. Keep Kafka, RabbitMQ and NATS as three independent features of `rustra-brokers`. The façade selects them additively. Neither the contract nor the adapters depend on the web layer. PostgreSQL implements a checkpoint contract used by the Kafka adapter.

Use the P07 transaction to enqueue a complete event and reserve capacity. Use a short claim statement with [PostgreSQL SKIP LOCKED](https://www.postgresql.org/docs/17/sql-select.html) and an expiring attempt number. This releases the connection during publication. Holding locks across broker operations would consume the pool during an outage. Confirm, then conditionally finalize the same claim. A stale completion cannot decrement capacity or overwrite a newer claim.

Use an inbox keyed by queue, subscriber and event ID. The handler's database changes, completed receipt and any terminal dead letter share a transaction. A savepoint rolls back failed effects while retaining the retry count. A SHA-256 fingerprint detects changed bytes under an existing ID. Exact replays preserve the original bytes. Retain the wire payload of failed messages in a restricted PostgreSQL table so a failure in the broker cannot prevent quarantine. This also handles a permanently unpublishable event.

For Kafka, choose explicit partition assignment with [rskafka](https://docs.rs/rskafka/0.6.0/rskafka/client/partition/struct.PartitionClient.html) and an external compare-and-set offset. The initial scope covers ordinary non-compacted topics with continuous offsets. Consumer group membership, rebalancing and Kafka transactions require a separate native integration. RabbitMQ uses a separate confirm channel per publication to prevent a delayed acknowledgement settling a different attempt. JetStream uses a file-backed work queue with an explicit durable consumer.

## Consequences

The design permits duplicate deliveries. Database effects can be deduplicated when all writes use the provided connection and receipt history is retained. External effects need their own idempotency boundary. Failed or uncertain publications go to manual review after the retry budget. Parallel publishers and deferred retries can reorder events. The capacity counter serializes reservations for a queue. Scale by selecting more queues and partitions where that trade-off is appropriate.

See [the broker matrix](../messaging.md), [the failure harness](../../tools/messaging.py) and [the verification record](../evidence/P13.md).
