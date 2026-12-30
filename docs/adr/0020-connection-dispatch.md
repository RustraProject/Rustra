# ADR 0020 · Reuse the HTTP/1 router for one connection

## Context

The [G07 listener](0019-dispatch-and-reservation.md) already constructs the route table once. It clones the router on accept and again for every call because Hyper invokes a shared service whereas Tower takes a mutable receiver. The [previous experiments](../evidence/P18.08c.md) could not separate scheduler variability from HTTP overhead and storage stalls.

## Decision

Keep the accept-time clone. Move it into a connection-local `RefCell` in the [HTTP/1 service](../../crates/rustra-web/src/server.rs). Borrow the router mutably only to construct the owned response future. The temporary guard drops at the end of the synchronous call. The future never awaits while holding the guard. There is no shared application lock. Each request still gets its own peer extension.

This is specific to the always-ready `Router<()>` driven by one HTTP/1 connection task. Do not extend the assumption to a reentrant service, a shared multiplexed service or a Tower service requiring readiness. Keep the header deadline, stream backpressure, connection limit, shutdown and socket handling unchanged. Exercise pipelined routes across four connections plus a large response and incremental echo in the [transport tests](../../crates/rustra-web/tests/transfer.rs).

Keep the existing PostgreSQL transaction path, stock constraint and outbox rollback. Use Docker-managed storage with the original durable `fdatasync` setting in the lab. No application or production cluster setting changes. The alternate method improved the write median but missed the simultaneous commit criterion.

## Consequences

The [hosted comparison](../evidence/P18.09.md) met the predefined throughput, scheduled p99 and idle memory limits. Trial ranges overlap. Do not rely on a specific speedup outside this VM. The [lab](../../tools/perf_lab_host.py) reconstructs the G07 control inside a disposable snapshot and uses the checked-out listener for the P18.09 candidate. Reverting the dispatch change requires restoring the per-call clone and updating that control. No public API or schema changes.
