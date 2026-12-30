# Background services and administration

Enable only the adapters in use. The [runnable contract](../examples/background/Cargo.toml) selects the complete set through the Rustra facade.

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["scheduler", "batch", "notification", "s3", "admin"] }
```

| Feature | Module and prerequisites |
| --- | --- |
| jobs | PostgreSQL queue, P13 events and retry |
| scheduler | jobs, Croner and Jiff |
| batch | PostgreSQL checkpoints |
| mail | Local SMTP transport |
| i18n | In-memory English and Persian catalogs |
| notification | P13 outbox, mail and i18n |
| files | Local file streams |
| s3 | files and a path-style S3 adapter |
| admin | PostgreSQL, P10 identity and audit, Axum routes |

## Start a worker

Apply the module SQL using application migrations before admitting traffic. The SQL constants are `jobs::SCHEMA`, `scheduler::SCHEMA`, `batch::SCHEMA`, `outbox::SCHEMA` and `admin::SCHEMA`. Apply jobs before scheduler. For disposable databases, `Queue::install` and `outbox::Store::install` install their own schemas. The example uses [isolated initialization](../examples/background/src/main.rs).

```rust
use rustra::{events::{Event, Retry}, jobs::{Handler, Queue}, postgres::PgPool};
use std::time::Duration;

async fn process(pool: PgPool, handler: &dyn Handler, stop: impl Future<Output = ()>)
    -> Result<(), Box<dyn std::error::Error>>
{
    let retry = Retry::new(3, Duration::from_millis(100), Duration::from_secs(2))?;
    let queue = Queue::new(pool, "reports", retry, 1000, Duration::from_secs(10))?;
    let event = Event::new("report.generate", 1, "request-42", &42_u64)?;
    queue.enqueue("report-42", &event).await?;
    queue.run_until(handler, stop).await?;
    Ok(())
}
```

Use a stable business key per queue. The same key and payload return `false` on retransmission, even with a new transport UUID. A different schema, version or payload returns `Conflict`. Scope keys to the tenant when queues are shared. Use `enqueue_in` inside a read-committed SQLx transaction to couple creation to a business write. Propagate enqueue failures to roll back. Capacity counts pending and running jobs. Configure the same limit on all producers.

[Implement Handler](../examples/background/src/workers.rs) with `async_trait`. Validate the event with `Event::read`, perform writes through the supplied connection, and return errors for failed attempts. Avoid transaction-control statements in callbacks. `run_one` claims one due item. Its return and `status` expose the attempt count and state. A worker records the attempt before running the handler. A failed effect is rolled back to a savepoint. Retries use capped exponential jitter. The attempt ceiling is frozen when enqueuing. Both persistent and transient failures count toward the ceiling. Timeouts use the same path. A process exit leaves a running job reclaimable after the deadline plus one second. A crash on the last allowed attempt becomes failed at the next eligible poll. The success marker and writes in that database transaction commit atomically. Use a downstream idempotency key or an outbox for external effects.

## Scheduling and imports

Call `Scheduler::register(queue, "daily", Schedule::cron("30 2 * * *", "America/New_York")?)` and poll `tick().await` on each instance. Apply `scheduler::SCHEMA` first. Use a dedicated queue for scheduled events. The generated P13 event is `rustra.schedule` version 1 with fields `schedule` and `due_ms`. Time is Unix milliseconds. The first occurrence is strictly after registration. Reopening the same specification preserves the cursor. A changed rule requires a new name or an explicit migration. Reserve the `schedule:` key prefix.

Fixed local times in a spring gap fire at the first valid instant if the calendar day still matches. A fixed time in a fall fold fires at its first occurrence. Wildcards follow Croner's interval semantics, skipping missing local times and observing repeated intervals. `Schedule::every` measures elapsed whole milliseconds. Late polls collapse due occurrences to one and preserve interval alignment. While the previous job is pending or running, its successor is skipped. A full queue leaves the cursor retryable. Clock injection via `Queue::with_clock` supports deterministic polling tests.

Use `Batch::open(pool, "snapshot.v1", total, 100, deadline)` for a stable, ordered input. `step` locks the cursor and passes one half-open range to `Chunk::apply`. A competing worker receives `Busy`. An error, cancellation or timeout discards both the changes and checkpoint. Reopen with the same snapshot name and total after restart. Never reuse that name for a reordered source. See [the interrupted import](../examples/background/src/workers.rs).

## Email notifications

[Queue a Notice](../examples/background/src/notices.rs) in a dedicated P13 outbox within `Database::transaction`. Configure a `Delivery` with `mail::Sink::local(port, from)` and an `i18n::Catalog`. Dispatch with `publish_one` or `run_until`. Only IPv4 loopback SMTP is supported. Use an isolated capture service with forwarding disabled. The transport accepts plain text, one recipient, a subject up to 256 bytes and a body up to 128 KiB. It enforces a five-second send deadline. Keep the outbox deadline longer than the send deadline. Delivery is at least once. Protect outbox rows and dead letters as personal data.

`Catalog::text` resolves Persian regional tags such as `fa-IR` to Persian. A missing entry falls back to English, then the original key. Unknown languages use English. The renderer is responsible for escaping plain text for its target context.

## File streams

```rust
let files = rustra::files::Files::local(private_directory, 16 * 1024 * 1024)?;
files.put("reports/summary.txt", &b"ready"[..]).await?;
files.get("reports/summary.txt", &mut writer).await?;
```

The [transfer contract](../examples/background/src/transfers.rs) shows both backends. Keys are at most 120 ASCII bytes with slash-separated segments using letters, digits, dot, underscore and hyphen. Absolute paths, empty segments and dot traversal are rejected. Local storage encodes the whole key as one leaf and refuses symlink reads. Use a private, pre-existing directory on a trusted filesystem. A temporary file in that directory is atomically renamed after a successful copy.

For S3, pass an explicit endpoint, bucket, region and runtime credentials to `S3::new`, then use `Files::s3`. Use HTTPS except for numeric loopback endpoints. Provision the bucket separately. The test creates a fresh MinIO bucket. Single PUT supports up to 5 GiB and uses a five-minute request deadline. Both stores stage input on disk in 64 KiB chunks. Budget disk space and concurrency accordingly. Dropping the upload while reading its source discards the staging file. Once the remote PUT has started, cancellation may leave a complete object after an ambiguous acknowledgement. Check it before retrying. Downloads stream into an AsyncWrite. Discard partial output on errors. Apply a caller deadline to user-controlled readers and writers.

## Administration

`Panel::default().router()` exposes no routes. Enable explicitly using `Panel::enable(pool, origin, resources, audit)`. [The registry and request examples](../examples/background/src/administration.rs) show the exact permissions. Register only trusted metadata. Mount the router behind verified P10 authentication and configure the P10 route policies for each operation. The panel requires a live `Identity` request extension and tenant. Never install a client-provided identity. Pass exactly the browser origin, without a trailing slash. Every mutation requires that Origin, including API writes. Keep session CSRF protection enabled upstream.

| Route | Request |
| --- | --- |
| `GET /admin/{resource}` | HTML table, filters and authorized forms |
| `POST /admin/{resource}` | Create using form fields |
| `POST /admin/{resource}/{id}/update` or `/delete` | Form update or deletion |
| `GET /admin/api/{resource}?field=title&value=ready&limit=20&offset=0` | Exact filter and ordered pagination |
| `POST /admin/api/{resource}` | Create from a JSON object of string fields and return the ID |
| `GET`, `PATCH`, `DELETE /admin/api/{resource}/{id}` | Projected record, partial update or deletion |

Data lives in an isolated JSONB record table. No schema discovery occurs. Each operation requires an explicitly listed role. Field read and write allowlists are independent. An empty list denies access. Forms include only readable, writable fields. Hidden fields cannot be filtered and unauthorized updates fail as a whole. A page contains up to 100 rows. Each field value is limited to 1024 bytes and requests to 32 KiB. The P10 audit sink receives decision, static operation, status and timestamp. Use a persistent sink in deployments needing durable audit. The example uses a bounded in-memory journal.

## Verify

Run `python -B tools/background.py` from the workspace with local Docker, Python 3 and Cargo. It provisions disposable PostgreSQL, MinIO and Mailpit on random loopback ports. A dedicated child exits with code 73 inside an open transaction. A second process checks recovery and the harness removes its containers. No external SMTP service is used. See [ADR 0013](adr/0013-background.md).

On Linux AMD64 Docker daemons the test uses the digest-pinned `dappros/minio` mirror. The manifest matches the original Linux AMD64 image from `minio/minio:RELEASE.2025-09-07T16-13-09Z`. The original repository denied the hosted runner's pull. Other architectures still need the original tag available locally or from the registry. This image runs only in the integration test. The S3 adapter does not depend on a particular container registry.
