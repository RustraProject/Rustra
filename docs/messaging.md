# Reliable messaging

Enable only the transports used by the application. The local [consumer](../fixtures/messaging/Cargo.toml) imports Rustra under a different name. The [executable example](../examples/messaging/src/main.rs) combines all three transports for testing.

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["outbox", "nats"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "signal"] }
```

| Feature | Included behavior |
| --- | --- |
| `events` | [Envelope, retry policy and transport contracts](../crates/rustra-events/src/lib.rs) |
| `outbox` | Events, PostgreSQL, [publisher worker](../crates/rustra-outbox/src/lib.rs), [transactional receiver](../crates/rustra-outbox/src/inbox.rs) and [checkpoint](../crates/rustra-outbox/src/offset.rs) |
| `kafka`, `rabbitmq`, `nats` | Events and the selected transport. Each can also be used with an application-owned persistence layer |

## Wire contract

Generate a UUID once with `Event::new`. Persist and resend the same bytes across retries. The envelope contains the canonical UUID string in `id`, a `schema` name, positive 16-bit `version`, `correlation`, optional W3C `traceparent` and a JSON `payload`. Identifiers and correlation strings allow 1–128 ASCII letters, digits and the characters `._-:`. The full encoded event is limited to 256 KiB. Broker-specific names have further constraints. Reject unknown schema versions explicitly and add migration code for each supported older version. The wire version is independent of the crate version.

```rust
use rustra::events::Event;

let event = Event::new("order.created", 1, "request-42", &42_i64)?;
let bytes = event.encode()?;
let received = Event::decode(&bytes)?;
let order_id = received.read::<i64>("order.created", 1)?;
assert_eq!(order_id, 42);
```

Inside a P11 instrumented handler, use `rustra::observability::tracing::current()` to obtain a correlation ID. Event creation captures the active span. The consumer polls the handler with the decoded remote context. It does not forward arbitrary headers, trace state or baggage. See the [request round trip](../crates/rustra-observability/tests/events.rs). Payloads can still contain sensitive business data. Limit access to the broker and database, keep credentials out of events and logs and use private authenticated endpoints with appropriate transport security.

## Commit an order and an event

Apply the [schema](../crates/rustra-outbox/schema.sql) in a versioned application migration. The example uses `Store::install` to bootstrap an empty disposable database. P07's demonstration table is independent. A service adopting the relay must enqueue the complete event in the same transaction as the business row. Existing table contents need a separate application-specific backfill.

```rust
use rustra::{
    events::{Event, Retry},
    outbox::Store,
    postgres::{DataError, Database, sqlx},
};
use std::time::Duration;

async fn place(db: &Database, id: i64, request: &str)
    -> Result<(), Box<dyn std::error::Error>>
{
    let retry = Retry::new(5, Duration::from_millis(100), Duration::from_secs(8))?;
    let store = Store::new(db.clone(), "orders", retry, 1_000)?;
    let event = Event::new("order.created", 1, request, &id)?;
    db.transaction(Default::default(), async |tx| {
        sqlx::query("INSERT INTO orders (id) VALUES ($1)")
            .bind(id).execute(tx.connection()).await?;
        store.enqueue(tx, &event).await?;
        Ok::<(), DataError>(())
    }).await?;
    Ok(())
}
```

Bind each logical queue to one destination and configure the same capacity and policy on all workers. The queue counter includes leased and deferred records. A full queue returns `DataError::Constraint` and makes the enclosing transaction rollback-only. Propagate this error and apply admission control to callers. The event identity deduplicates replay of a committed event. Deduplicate client submissions separately with a business key.

## Run the publisher and consumer

A [Publisher](../crates/rustra-events/src/lib.rs) reports success after broker confirmation. Use `store.publish_one(&mut publisher)` in an existing scheduler or `store.run_until(&mut publisher, shutdown)` with a future returning `()`. The relay runs one attempt at a time, polls an empty queue every 200 ms, stops claiming work on shutdown and drains the current step. The default publish deadline is eight seconds, configurable from 100 ms through 60 seconds. A lease lasts one second longer. The outer step has an additional 30-second budget for database work. The sample [relay](../examples/messaging/src/transport.rs) establishes fresh connections on each attempt to make service restarts observable. Supervise connection replacement after transport errors. A storage failure or a superseded lease is returned to the supervisor.

* A claim increments the attempt number. Network calls run without a database transaction. An interrupted attempt becomes eligible again after its lease expires. A late worker cannot settle a newer attempt. Multiple workers can claim different rows. Delivery order across workers and retries is not guaranteed.
* `Retry::new(attempts, base, cap)` accepts 1–32 attempts and 1 ms through 60 seconds. The first attempt counts. The upper delay doubles to the cap. Equal jitter samples between half that upper value, rounded up, and the upper value. Database timestamps preserve eligibility across restarts. A lost final confirmation is recorded as uncertain.
* Use `store.consume_one("ledger", &mut consumer, &handler)` or call `apply` before acknowledging a native delivery. Each adapter allows one outstanding delivery. A second pull or an ack without a delivery returns `Pending`. On cancellation or settlement error discard the receiver, reconnect and allow replay.
* The [handler example](../examples/messaging/src/database.rs) executes SQL using the supplied connection. `Failure::Retry` rolls back the savepoint and persists a delay. A handler call exceeding ten seconds follows the same path. `Failure::Reject` immediately quarantines the message. An empty pull returns `Idle`. Poll with a delay and a shutdown signal. Keep subscriber names stable across replicas.
* A committed receipt suppresses repeated effects within the same database. A second payload with the same ID and different bytes is quarantined. External API calls, emails and writes through a separate connection require independent idempotency. Crashes can result in repeated publication and delivery. There is no end-to-end exactly-once guarantee.

## Broker matrix

| Transport | Publish and receive | Acknowledgement and recovery | Scope and limits |
| --- | --- | --- | --- |
| [Kafka](../crates/rustra-brokers/src/kafka.rs) | `Partition::connect` takes bootstrap brokers, topic, partition and a checkpoint. Single uncompressed records with the [Krafka producer and consumer](https://docs.rs/krafka/0.25.0/krafka/) | The producer waits for all in-sync replicas to acknowledge the record and checks the assigned offset. The consumer seeks to the durable checkpoint before polling and disables automatic commits. `Store::offset` persists the next offset by compare-and-set after the inbox commit. It starts at zero | Assign partitions explicitly. Use a stable queue per cluster and topic. Require continuous retained offsets and a non-compacted, non-transactional topic. A gap requires operator reconciliation. [Kafka consumer-group coordination](https://kafka.apache.org/39/design/design/) is outside this adapter |
| [RabbitMQ](../crates/rustra-brokers/src/rabbitmq.rs) | `Rabbit::connect` takes native connection options and a durable queue. Persistent, mandatory publication through the default exchange, a separate confirm channel and Basic.Get | [Publisher confirms and consumer acknowledgements](https://www.rabbitmq.com/docs/confirms) are separate. Unroutable or negatively acknowledged sends fail. An unacked delivery becomes eligible when the connection closes | One pull at a time. Queue limit 10,000 with reject-publish overflow. Match declaration arguments when provisioning ahead of time |
| [NATS JetStream](../crates/rustra-brokers/src/nats.rs) | `JetStream::connect` takes URL, stream, exact subject and durable name. File-backed work queue with a publish acknowledgement | [Durable pull consumer](https://docs.nats.io/nats-concepts/jetstream/consumers), explicit double acknowledgement and a five-second ack wait on creation. Long handlers can be redelivered | One unacked delivery per durable. New streams reject new writes at 10,000 messages or 256 MiB. Use a single logical consumer for each work-queue subject |

Transport calls have eight-second operation deadlines. Configure the corresponding broker-side size and retention limits. Use `from_client` or `from_connection` to supply a configured native client. The façade exposes each driver in its adapter module. Enable any additional TLS or authentication features on the matching native dependency in the application. The test brokers are disposable single nodes on isolated Docker networks with loopback host ports. This setup measures restart behavior and does not establish replicated durability.

## Dead letters and retention

Query failed records without exposing payloads in operational output.

```sql
SELECT queue, subscriber, event_id, reason, attempts, recorded_at
FROM rustra_dead_letters
ORDER BY recorded_at;
```

An empty subscriber denotes publication failure. Malformed input has an empty event ID and a fingerprint of its bytes. Retained bodies are capped at 256 KiB. Review uncertain sends against business state before retrying. Repair schema or handler errors before replay. A terminal receipt for the same subscriber and event ID suppresses redelivery. Use a reviewed reconciliation transaction or a compensating event with a distinct business key when appropriate. Keep receipts and sent IDs for at least the longest permitted replay window. Archive settled rows and restricted dead letters according to application policy. The framework never purges that history automatically.

## Reproduce

```sh
cargo test --locked -p rustra-events
cargo test --locked -p rustra-observability --test events
python -B tools/messaging.py
cargo xtask verify
```

Pass `--broker kafka`, `--broker rabbitmq` or `--broker nats` to run a single scenario. The [harness](../tools/messaging.py) creates its own databases, workers and containers. It kills a worker at a confirmation barrier and restarts the broker after a separate unacknowledged receipt. Run only against those disposable services. See the [verification record](evidence/P13.md).
