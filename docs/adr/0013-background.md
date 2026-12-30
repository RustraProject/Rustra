# ADR 0013 · Durable worker boundaries and opt-in administration

Accepted for P15. See the [usage guide](../background.md).

## Context

A scheduler and multiple workers can run in different processes. Restarts can race with a lease expiry. A business write can succeed before a network acknowledgement. A generic admin panel can reveal sensitive fields through filters and form values as well as serialized output.

## Decision

Use the P07 PostgreSQL pool and P13 event envelope, trace context and retry policy. Persist each job key for the life of its business operation. Each worker claims a due row with a short committed statement and uses the incremented attempt as a fence. It locks the claimed row for the effect transaction. A savepoint rolls back failed effects before recording a retry. The final state and successful effects commit together. PostgreSQL also owns the schedule cursor, prior job reference and per-snapshot batch checkpoint.

Use Croner with Jiff and bundled time zones so calendar calculations work on Windows without the retired chrono dependency. Enable only Croner's Jiff feature. Its optional std forwarding otherwise adds chrono to the lockfile. Use elapsed milliseconds for intervals. The schedule coalesces missed polls and skips overlaps. The P13 outbox owns delivery to a loopback-only SMTP sink. Localization happens at dispatch. Lettre uses the quoted_printable 0.5.2 encoder. Its packaged license is 0BSD. The [dependency policy](../../deny.toml) scopes that license to this exact crate version for review on upgrades. Rustra retains its dual license.

Keep local files and path-style S3 behind separate features in the existing storage crate. Stage incoming streams on disk to enforce byte limits and give single-PUT uploads a known length. Local names are flat and encoded. Only an explicit registry enables administration. Reuse P10 verified identity and audit types, bind all record selectors including tenant, and select visible fields before rendering.

## Consequences

Job handlers and import callbacks hold a database connection. Configure their deadlines, the statement timeout and pool sizes together. Keep network delivery outside those transactions. Producers serialize capacity checks per queue at PostgreSQL's default read-committed isolation. Coordinate clocks across hosts. A lease is a recovery delay and the row lock fences work still in progress.

The durable job key history and SMTP outbox require a retention plan. Purging a key allows reuse. The P13 outbox can deliver again after an ambiguous acknowledgement. File staging trades local disk for bounded memory and simple cancellation semantics. Admin manages registered string fields in a dedicated table. Arbitrary SQL tables, automatic schema discovery, public SMTP, file multipart upload and deployment are outside this decision.
