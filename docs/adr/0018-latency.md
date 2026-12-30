# ADR 0018 · Small HTTP frames and PostgreSQL transaction setup

## Context

The [previous series](../evidence/P18.07.md) found large differences even between identical control binaries. A transaction window also lost two responses. A loopback client, the server and a containerized PostgreSQL cluster shared the host. A scheduled p99 includes dispatch delay and cannot establish where a stall occurred.

## Decision

Measure CPU work independently from wall time. Compare Axum, the previous Rustra listener, a direct Hyper adapter and the new listener under Callgrind. Preserve peer extraction, deadlines, connection limits and shutdown on all Rustra paths. Keep the existing Tower adapter. The alternative using a closure and `oneshot` executed more instructions. Do not remove peer information to match a control that does less work.

Request `TCP_NODELAY` once per accepted socket in the [HTTP/1 listener](../../crates/rustra-web/src/server.rs). This reduces the time a small write can spend behind an unacknowledged segment. Setting the socket option is best effort. Failure leaves the system default in effect and the connection usable. This policy applies to the managed listener. An application serving the embedded router itself controls its own sockets. Test both a timed five-frame stream and 1 MiB fixed and streamed transfers. Sending small writes promptly can increase packet count. The loopback experiment does not predict bandwidth on a remote network.

Start a [transaction](../../crates/rustra-sqlx/src/transaction.rs) with a single static SQL statement for the isolation level and access mode. Use SQLx's transaction owner and retain explicit rollback, cancellation handling, savepoints, timeout scope and commit error handling. The [live contract](../../examples/postgres-contract/src/transactions.rs) reads the effective settings for all six combinations on a reused connection. Keep the same transaction setup in the raw and P05 controls. Only the diagnostic pair deliberately differs in setup. Preserve the three [mutations](../../fixtures/performance/api/src/database/workload.rs), including the check on stock.

## Consequences

The [lab](../../tools/perf_lab.py) uses independent client, server and PostgreSQL CPU sets in a disposable loopback network. Preserve synchronous commit and fsync. Count selected socket writes under strace separately from stage timings. Observe WAL counters, active backends, statement totals and database state. Keep warm-up and diagnostics out of measured latency ranks. Pool acquisition and transaction start share a timer. The final timer includes commit or rollback and the response. A slow commit can still dominate the tail. Grouped statement execution times are insufficient to estimate client-visible commit latency.

Keep the [original decision rules](0016-measurements.md) and [raw observations](../evidence/P18.08.md), including unstable windows and identical-control drift. Validate the client schedule independently of response correctness. Guest CPU placement cannot reserve the host's physical cores or storage. A successful replay cannot explain a previous timeout by itself. Retain the previous evidence and revisit unresolved release criteria before P19.01.
