# ADR 0015 · Order boundaries, projections and adoption controls

Accepted for P17. [Run the applications](../reference.md).

## Decision

Keep the original hello and in-memory users contracts for their existing consumers. Add the database-backed directory and the order service as independently locked consumers. Reuse the same SQL, validation rules, credential policy, OpenAPI data, migrations and HTTP checks across the three directory programs. This measures a narrow integration task. It does not measure a developer's productivity.

For the comparison, use [Summer's web plugin](https://docs.rs/summer-web/0.7.3/summer_web/) and the published Summer 0.7.2 configuration API. Pin serde-toml-merge to 0.3.11 to match Summer's TOML table type. Keep [Summer's manifest](../../fixtures/reference/summer/Cargo.toml) in its own workspace. Its logging setup requires chrono, which has an [unmaintained advisory](https://rustsec.org/advisories/RUSTSEC-2026-0543.html). The repository inventory reports this explicitly for the pinned external control. The control cannot depend on Rustra. Production and application graphs reject chrono and Summer. Reassess the exact version and checksum at every update. The [boundary tests](../../tools/reference_policy.py) exercise leakage, a changed version and an altered checksum. No cargo-deny advisory suppression was added.

## Consistency

One order and stock database offers the strongest local invariant at the lowest operational cost. Use a single transaction with an ID uniqueness constraint, a guarded decrement and an outbox write. Protect against handled queue failures with `Tx::mark_rollback_only`. A named insert future lets the P13 store participate in Send HTTP futures and asynchronous event handlers without introducing another callback lifetime.

Separate order and inventory databases belong to separate processes. Avoid holding a transaction while doing network I/O. A short database lease identifies a due step. Conditional updates advance the current revision. Repeating an uncertain step uses the original request ID, SKU and quantity. A distinct compensating step releases a reservation after a confirmed business rejection. Losing a response during the release must leave the coordinator able to retry. Local rollback cannot reverse a committed operation in another database.

A durable projection worker consumes versioned snapshots from the outbox. The read table and the notification queue update in one transaction. Each projection only accepts a newer revision. A separate read database would add another failure boundary with little value for this demonstration, so the read model has a distinct table in the coordinator database. A revision lookup protects cache readers against stale concurrent fills. The dashboard reads aggregate counts and never displays customer credentials.

## Consequences

The application owns the worker and stops accepting requests before signalling it to stop. After ten seconds a stuck worker is aborted. In-flight SQL work rolls back on drop and outstanding leases become eligible again. The database lease controls simultaneous work. It does not make the transport exactly-once. A partially completed SMTP conversation can produce duplicate external delivery. Remote outages defer progress until the process and peer are available again. Permanent protocol mismatches require operator intervention. The coordinator and peer run on trusted loopback for the example. Neither the inventory endpoint nor the operations dashboard should be exposed on a public interface without authentication and network policy.
