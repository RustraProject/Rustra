# 0007. Keep request telemetry optional and isolate export failures

Accepted for P11. The facade feature `observability` selects one crate with six modules for logging, metrics, tracing, health, OTLP and management. Adding `postgres` or `security` activates the corresponding adapter via weak feature forwarding. The standalone consumer has neither SQLx nor JWT validation. Conversely, the minimal, default and web consumers avoid OpenTelemetry and Prometheus. This avoids forcing a network exporter or database driver into the core.

## Lifecycle and request identity

The host now exposes a fallible router installation step with a read-only lifecycle context and the validated settings. Creating another lifecycle inside a probe handler would leave it disconnected from actual host transitions. The P02 plugin stops after request tasks are joined. Register telemetry first so later plugins can emit spans during reverse-order teardown.

An outer Axum layer derives the operation from the registered template. W3C context follows the future through OpenTelemetry's context adapter. A typed ID extension connects P05's problem body to the trace while keeping error handling independent of OpenTelemetry. The existing error ID still works without telemetry. A server span provides a fresh request ID for each hop. A client-supplied request ID cannot become a log field. The JSON subscriber is installed explicitly by an application, so loading a library never takes ownership of the global subscriber.

PostgreSQL timing uses an explicit future wrapper and an enumerated operation. This supports SQLx directly without relying on statement logs, parsing SQL or logging parameters. The application must wrap the operations it wants to measure. A fixed route vocabulary, method buckets and status classes bound metric dimensions for a fixed router. Raw identifiers never become labels.

## Failure and overload

The OpenTelemetry SDK generates spans and the official OTLP HTTP exporter encodes the trace payload. A custom span processor handles admission into a bounded Tokio channel. A synchronous exporter on the request path could stall handlers. A single worker batches up to 64 spans, prevents concurrent export storms and counts failures without a log per span. Failed batches are discarded. The trade-off is telemetry loss under load or during a receiver outage. The final drain has its own deadline. Aborting the worker accounts for queued and in-flight spans using drop guards. The service never gates readiness on the Collector.

Startup and liveness depend on host state alone. Readiness also runs required dependency checks inside a shared timeout. The default probe responses contain no configuration. Detailed management requires an explicit P10 authority. The allowlist exposes service name, effective port and shutdown timeout only. Remote shutdown requires an explicit signal, the operator scope and role, a second role and a single-use request key.

## Verification

See the [operations guide](../observability.md), [test record](../evidence/P11.md) and [coverage ledger](../TRACEABILITY.md). The integration harness compares span IDs in the Collector output rather than inferring propagation from equal response headers.
