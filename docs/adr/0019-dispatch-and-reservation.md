# ADR 0019 · HTTP dispatch and guarded PostgreSQL writes

## Context

The [interrupted P18.08 run](../evidence/P18.08.md) missed the single-client target. The long tail included waits while multiple clients updated a single inventory row. Keep the 15-second header deadline, peer identity, streaming policy, bounded shutdown, database durability, stock constraints and error contracts. Use the existing [decision rules](0016-measurements.md) and retain earlier evidence.

## Decision

Use a Hyper service function over the already prepared Axum `Router<()>`. Attach the accepted socket address on every request. Axum's ready router can be called immediately on a clone. The direct call returns the router future without a second readiness adapter. This is specific to the concrete router. A generic Tower service with backpressure would need to be polled for readiness. Continue to test peer extraction and streamed transfers on a reused connection. The [previous listener decision](0018-latency.md) rejected an adapter using `oneshot`. The current path avoids that wrapper. The control still measures it separately.

Shorten the time spent waiting for client round trips inside a write transaction.

- In [the PostgreSQL outbox](../../crates/rustra-outbox/src/lib.rs) bind queue, capacity, event ID and payload once. The conditional upsert reserves one queue slot. Only its returned row can feed the outbox insert in the same statement. Check the command's affected row count. A full queue still returns `Constraint` and poisons the transaction even when the caller catches the error. A rejected event cannot leave a counter increment committed.
- In the [reference order service](../../fixtures/reference/orders/src/commands.rs), return the purchase from the insert. On conflict, issue a separate idempotency lookup so that the winner of a concurrent insert is visible in a fresh READ COMMITTED snapshot. Preserve the stock check and transactional event insert.
- In the [measurement workload](../../fixtures/performance/api/src/database/workload.rs), connect the inventory update, order insert and event insert via data-modifying CTEs. A missing reservation produces zero rows and fails the operation. Keep the same three logical changes and explicit transaction boundary for Axum, Rustra and P05. The previous workload remains a [separate control](../../fixtures/performance/controls/three_statements.rs). Timing the simplified workload does not measure a complete service with a broker.

## Consequences

The [lab](../../tools/perf_lab_host.py) rebuilds the previous adapter and transaction workload from a temporary source copy. Each measured process gets the same transport settings. Both transaction variants use one `BEGIN` with the same characteristics. The new statement executes once per transaction, so the observer reconciles a single WITH call with stock, order, outbox, commit and rollback counts. A separate disposable check races two buyers for the last item and forces an outbox failure for every target.

The new statements still hold conflicting row locks until commit. A slow synchronous WAL flush can stall a client and its scheduled queue. Do not retry mutations, disable durability, change the input rate or enlarge timeouts to make a run qualify. The [new measurements](../evidence/P18.08b.md) distinguish wall-clock targets from repeatable implementation effects. Reverting the adapter restores the previous Tower layer. Reverting either SQL path needs no schema migration.
