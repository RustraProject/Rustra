# Capability ledger

Each planned component maps to a [plan row](PLAN.md) and its acceptance check. Named responsibilities may share a crate. Pending checks have no execution evidence yet.

| Phase | Component | State | Test or planned check |
| --- | --- | --- | --- |
| P01 | rustra | verified | examples/hello/tests/http.rs |
| P02 | rustra-core | verified | crates/rustra-core/tests/plugins.rs |
| P02 | rustra-context | verified | crates/rustra-web/tests/shutdown.rs |
| P03 | rustra-di | verified | crates/rustra-di/tests/graph.rs and wire doctests |
| P02 | rustra-config | verified | crates/rustra-config/tests/layers.rs |
| P04 | rustra-macros | verified | examples/controllers/tests/parity.rs and compile-fail doctests |
| P09.01 | rustra-cli generation | verified | [Project builds](evidence/P09.md), tools/cli.py and rustra-cli/tests/generation.rs |
| P09.03 | CLI diagnostics and API export | verified | doctor_distinguishes_warnings_configuration_and_bad_graphs and export_is_repeatable_and_keeps_existing_api_interface |
| P09.04 | PostgreSQL schema generation | verified | tools/cli.py schema snapshots, SELECT-only role, preview, HTTP list and rejected POST |
| P01–P15 | rustra-test | active | [TestApp, bounded responses and ManualClock](../crates/rustra-test/src/lib.rs) exercised by users and background. Service fixtures live under tools/ |
| P01 | rustra-web | verified | [Shutdown](../crates/rustra-web/tests/shutdown.rs) and [early rejection with a split body](../crates/rustra-web/tests/early_response.rs) from P10.02. |
| P05 | rustra-validation | verified | examples/users/tests/api.rs and extractors.rs |
| P05 | rustra-error | verified | examples/users/tests/api.rs including rejected middleware responses |
| P08 | rustra-openapi | verified | examples/users/tests/contract.rs and tools/clients.py |
| P06 | rustra-data | verified | DataError and PoolPolicy in rustra-sqlx, postgres-contract/src/main.rs |
| P06 | rustra-sqlx | verified | examples/postgres-contract/src/users.rs and offline query JSON |
| P07 | rustra-repository | verified | rustra-macros/src/entity.rs and postgres-contract/src/repository.rs |
| P07 | rustra-transaction | verified | rustra-sqlx/src/transaction.rs and postgres-contract/src/transactions.rs |
| P06 | rustra-migration | verified | Database::migrate and examples/postgres-contract/migrations |
| P12.03 | [rustra-redis](../crates/rustra-cache/src/redis.rs) | verified | [Redis contract](../examples/storage-contract/src/caching.rs) covers namespaces, TTL, late fills, 32 readers, outage and repair. [Evidence](evidence/P12.md) |
| P12.02 | [rustra-cache](../crates/rustra-cache/src/lib.rs) | verified | [Local tests](../crates/rustra-cache/tests/local.rs) cover capacity, expiry and 48 readers. [PostgreSQL](../examples/storage-contract/src/caching.rs) checks commit and rollback for both stores. |
| P12.04 | [rustra-mongodb](../crates/rustra-storage/src/mongodb.rs) | verified | [MongoDB contract](../examples/storage-contract/src/main.rs) covers indexes, duplicate insertion, nested fields, deletion and concurrent reads. |
| P12.05 | [rustra-search](../crates/rustra-storage/src/search.rs) | verified | [OpenSearch contract](../examples/storage-contract/src/main.rs) covers mapping, six writes, three ordered pages, empty search and deletion. |
| P10.02 | [rustra-security](../crates/rustra-security/src/middleware.rs) | verified | Policy defaults, bearer challenge and private management routes. See [evidence](evidence/P10.md). |
| P10.02 | [rustra-authorization](../crates/rustra-security/src/authorization.rs) | verified | Scope, client role, subject ownership and two independent record sets. See [evidence](evidence/P10.md). |
| P10.01 | [rustra-oauth2](../crates/rustra-security/src/oauth2.rs) | verified | Issuer discovery, expiry, signature, audience and Keycloak key rotation. See [evidence](evidence/P10.md). |
| P10.03 | [rustra-oidc](../crates/rustra-security/src/oidc.rs) | verified | Authorization code with PKCE, browser binding, state reuse and ID token validation. See [evidence](evidence/P10.md). |
| P10.03 | [rustra-session](../crates/rustra-security/src/session.rs) | verified | Host-only cookies, rotation, CSRF, local logout and replay. See [evidence](evidence/P10.md). |
| P10.04 | [rustra-cors](../crates/rustra-security/src/cors.rs) | verified | Allowed origins, rejected origins and preflight restrictions. See [evidence](evidence/P10.md). |
| P10.04 | [rustra-rate-limit](../crates/rustra-security/src/rate_limit.rs) | verified | Peer window, explicit proxy, spoofed forwarding, duplicate writes and 429. See [evidence](evidence/P10.md). |
| P10.04 | [rustra-audit](../crates/rustra-security/src/audit.rs) | verified | Structured security decisions, raw credential and payload absence. See [evidence](evidence/P10.md). |
| P14.04 | [rustra-grpc](../crates/rustra-realtime/src/grpc.rs) | verified | Tonic unary and server-streaming with client cancellation, an absolute deadline and transport status. [Real RPC tests](../fixtures/realtime/tests/protocols.rs) |
| P13.05 | [rustra-kafka](../crates/rustra-brokers/src/kafka.rs) | verified | Assigned partition, durable offset after commit, replay, connection restart and terminal failures. [Evidence](evidence/P13.md) |
| P13.04 | [rustra-rabbitmq](../crates/rustra-brokers/src/rabbitmq.rs) | verified | Durable queue, mandatory persistent sends, publisher confirmation, manual ack and restart. [Evidence](evidence/P13.md) |
| P13.03 | [rustra-nats](../crates/rustra-brokers/src/nats.rs) | verified | JetStream work queue, server publish receipt, pull delivery, lost ack and recovery. [Evidence](evidence/P13.md) |
| P13.01 | [rustra-events](../crates/rustra-events/src/lib.rs) | verified | [Wire checks](../crates/rustra-events/tests/wire.rs) and [P11 trace round trip](../crates/rustra-observability/tests/events.rs). [Evidence](evidence/P13.md) |
| P13.02 | [rustra-outbox](../crates/rustra-outbox/src/lib.rs) | verified | [Order and inbox race](../examples/messaging/src/database.rs), [worker leases](../examples/messaging/src/workers.rs) and [durable receipt](../crates/rustra-outbox/src/inbox.rs). [Evidence](evidence/P13.md) |
| P15.01 | [rustra-scheduler](../crates/rustra-scheduler/src/lib.rs) | verified | Gap and fold, aligned intervals, two schedulers and skipped overlap in the [worker contract](../examples/background/src/workers.rs) |
| P15.02 | [rustra-jobs](../crates/rustra-jobs/src/lib.rs) | verified | First-attempt success, retry, exhaustion, process interruption, lease recovery and replay with effect counts in [PostgreSQL](evidence/P15.md) |
| P15.03 | [rustra-batch](../crates/rustra-batch/src/lib.rs) | verified | [Interrupted import](../examples/background/src/workers.rs) rolls back writes, rejects overlapping workers and resumes at 2 of 5 |
| P15.04 | [rustra-mail](../crates/rustra-mail/src/lib.rs) | verified | Invalid envelopes and headers rejected, one captured [Mailpit delivery](../tools/background.py) |
| P15.05 | [rustra-i18n](../crates/rustra-i18n/src/lib.rs) | verified | English and Persian, regional resolution, missing keys and English fallback in SMTP |
| P15.06 | [rustra-notification](../crates/rustra-notification/src/lib.rs) | verified | [P13 outbox integration](../examples/background/src/notices.rs) covers rollback, rejected schema, dispatch and idle poll |
| P15.07 | [rustra-storage](../crates/rustra-storage/src/files.rs) | verified | [Local and MinIO](../examples/background/src/transfers.rs) large streams, traversal, limits, empty objects and cancelled overwrite |
| P15.08 | [rustra-admin](../crates/rustra-admin/src/lib.rs) | verified | [UI and API requests](../examples/background/src/administration.rs) cover opt-in, roles, audit, tenant boundaries, field projection and CRUD |
| P15.09 | [Background integration](../tools/background.py) | verified | [Separate consumer](../fixtures/background/Cargo.toml), feature trees and [process restart evidence](evidence/P15.md) |
| P16.01 | [rustra-resilience](../crates/rustra-resilience/src/lib.rs) | verified | Monotonic budgets, bounded admission, cancellation, single half-open trial and stale completions under controlled time |
| P16.02 | [rustra-discovery](../crates/rustra-discovery/src/lib.rs) | verified | OS resolver, bounded origin and file parsing, failed refresh retention and live membership changes |
| P16.03 | [rustra-http-client](../crates/rustra-http-client/src/lib.rs) | verified | Pinned transport, origin-only targets, redirects disabled, cancellation, response limits and deadline through the last chunk |
| P16.04 | [rustra-gateway](../crates/rustra-gateway/src/lib.rs) | verified | [Loopback contracts](../examples/gateway/tests/contract.rs) exercise route and header policies, P10 identity, P11 trace context, failover, health and write replay |
| P16.05 | [Catalog gateway](../examples/gateway/src/main.rs) | verified | [Local evidence](evidence/P16.md) covers interruption and recovery, request and retry bounds, overload, demo and [isolated consumer](../fixtures/gateway/Cargo.toml) |
| P14.03 | [rustra-websocket](../crates/rustra-realtime/src/websocket.rs) | verified | [Socket tests](../fixtures/realtime/tests/protocols.rs) exercise heartbeat loss, abrupt close, tenant isolation, anti-spoofing and bounded slow consumer eviction |
| P14.02 | [rustra-sse](../crates/rustra-realtime/src/sse.rs) | verified | [sse_order_resume_and_release](../fixtures/realtime/tests/sse.rs) verifies two ordered IDs, disconnect cleanup, gap replay, live delivery and invalid cursors. [Independent evidence](evidence/P14.md#independent-sse-run) |
| P14.05 | [rustra-graphql](../crates/rustra-realtime/src/graphql.rs) | verified | [Query tests](../fixtures/realtime/tests/protocols.rs) validate depth, cost, expansion and one grouped author load across aliases |
| P11.01 | [rustra-logging](../crates/rustra-observability/src/logging.rs) | verified | JSON access events, request IDs, shutdown summary and sensitive marker absence. [Evidence](evidence/P11.md) |
| P11.01 | [rustra-metrics](../crates/rustra-observability/src/metrics.rs) | verified | Template labels, bounded verbs and status classes. Live scrape checked with promtool. [Evidence](evidence/P11.md) |
| P11.01 | [rustra-tracing](../crates/rustra-observability/src/tracing.rs) | verified | W3C parent and child IDs across two processes, P05 error ID and explicit PostgreSQL spans. [Evidence](evidence/P11.md) |
| P11.02 | [rustra-health](../crates/rustra-observability/src/health.rs) | verified | Dependency-free probes, stalled check and timed recovery after a database outage. [Evidence](evidence/P11.md) |
| P11.04 | [rustra-opentelemetry](../crates/rustra-observability/src/otlp.rs) | verified | Collector file output, final span flush, overload, stalled and absent receivers. [Evidence](evidence/P11.md) |
| P11.03 | [rustra-actuator](../crates/rustra-observability/src/actuator.rs) | verified | Keycloak roles and scopes, safe effective settings, explicit shutdown and separate grant. [Evidence](evidence/P11.md) |

| Additional obligation | Phase | State | Check |
| --- | --- | --- | --- |
| Axum reference | P00 | verified | axum-baseline reference_response |
| Contract comparison and export | P08 | verified | rustra-cli/tests/check.rs and examples/users/generated |
| Plugin capability graph | P04.02 | verified | graph_validated_before_start |
| Configuration derive | P04 | verified | renamed_crate_produces_the_same_http_contract |
| Explicit consumer isolation | P01 | verified | cargo xtask verify minimal, web and default consumers |
| MySQL and SQLite | P12.01 | verified | [Adapters](../crates/rustra-storage/src/lib.rs), [file and InnoDB contracts](../examples/storage-contract/src/sql.rs), [in-memory SQLite](../crates/rustra-storage/tests/sqlite.rs) |
| Diesel and SeaORM | P12.06 | verified | [Shared SQLite file](../examples/storage-contract/src/sql.rs), committed data and rollback across APIs |
| Storage consumer | P12.06 | verified | [Separate manifest](../fixtures/storage/Cargo.toml) and [six feature trees](../tools/storage.py) |
| OIDC generator | P10.05 | verified | [CLI templates](../crates/rustra-cli/templates/authority.rs.txt), [Keycloak HTTP check](../tools/security.py) and [contract tests](../crates/rustra-cli/tests/oidc.rs) |
| Redis + OIDC generator | P09.02, P12.07 | verified | [Combined preset](../tools/preset.py) with PostgreSQL, Redis interruption, Keycloak, OpenAPI and image migrations. [Evidence](evidence/P12.md) |
| SQL readiness | P11.02 | verified | [Two-service test](../tools/operations.py) checks 503 while live stays 200 and recovery within ten seconds. |
| Observability consumer | P11.01 | verified | [Standalone crate](../fixtures/observability/) and dependency graph checks. |
| Operations assets | P11.05 | verified | [Collector](../ops/collector.yaml), [dashboard](../ops/grafana.json), [Grafana and PromQL test](../tools/dashboard.py), [Loki setup](observability.md) |
| Publisher crash and broker restart | P13.06 | verified | [Live contract](../tools/messaging.py) kills the worker after confirmation, restarts each broker, checks deduplication, retry limits and progress after poison messages |
| Messaging feature isolation | P13.06 | verified | [Separate consumer](../fixtures/messaging/Cargo.toml) and [per-feature trees](../xtask/src/main.rs) |
| Shared tenant rooms and HTTP | P14.01 | verified | [Domain tests](../crates/rustra-realtime/src/tests.rs), [HTTP requests](../fixtures/realtime/tests/common/mod.rs), [API guide](realtime.md) |
| Concurrent transports and shutdown | P14.06 | verified | [Live contract](../tools/realtime.py), [cross-protocol and shutdown tests](../fixtures/realtime/tests/protocols.rs), [listener](../crates/rustra-realtime/src/server.rs) and [external consumer](../fixtures/realtime/Cargo.toml) |
| HTTP client | P16.03 | verified | [Bounded single-attempt adapter](gateway.md) with socket pinning, absolute deadline and cancellation |
| Hello and incremental adoption | P17.01 | verified | [Existing Axum routes](../fixtures/reference/adoption/src/main.rs), namespacing and [database-free hello](../examples/hello/src/main.rs) tested over HTTP |
| PostgreSQL directory | P17.02 | verified | [Users server](../fixtures/reference/directory/src/main.rs), [migration](../fixtures/reference/migrations/0001_directory.sql), [HTTP checks](../tools/reference_support.py), CLI contract compatibility |
| Orders and inventory | P17.03 | verified | [Transaction](../fixtures/reference/orders/src/commands.rs), [handled failure](../fixtures/reference/orders/examples/rollback.rs), outbox, trace context, cache and [dashboard](../fixtures/reference/orders/src/dashboard.rs) |
| Compensating Saga and CQRS | P17.04 | verified | [Coordinator](../fixtures/reference/orders/src/saga.rs), [peer](../fixtures/reference/orders/src/inventory.rs), [projection](../fixtures/reference/orders/src/projection.rs) and [crash recovery checks](../tools/reference.py) |
| Adoption comparison | P17.05 | verified | [Fresh build harness](../tools/compare_users.py), [Axum](../fixtures/reference/axum/src/main.rs), [Summer](../fixtures/reference/summer/src/main.rs), [measured evidence](evidence/P17.md) |
| Matched baseline and driver | P18.01 | verified | [P00 and P01 adapters](../fixtures/performance/plain/src/main.rs), [closed-loop driver and negative tests](../fixtures/performance/driver/src/main.rs), [rate and contract checks](../tools/perf_test.py) |
| HTTP, SQL, authorization and WebSocket | P18.02 | measured, inconclusive windows and one failed control | [Release comparison](../tools/perf_run.py) with [database](../fixtures/performance/api/src/database.rs) and [socket targets](../fixtures/performance/api/src/socket.rs) |
| Startup, shutdown, RSS, size, build costs | P18.03 | initial miss, within budget in P18.07 | [Process runner](../tools/perf_common.py) and [temporary builds](../tools/perf_build.py) |
| DI allocations and core line coverage | P18.04 | verified | [Static graph](../fixtures/performance/injection/src/main.rs) and [source coverage](../tools/perf_coverage.py) |
| Short and long stability | P18.05 | verified | [Bounded worker](../fixtures/performance/src/main.rs) and [resource supervisor](../tools/perf_soak.py), [two-hour run](evidence/P18/long.jsonl) |
| Comparison review and delivery gates | P18.06 | reviewed, release blocked | [Decision rules](adr/0016-measurements.md), [measured evidence](evidence/P18.md), [summary generator](../tools/perf_report.py) |
| HTTP dispatch, feature isolation and performance follow-up | P18.07 | measured, throughput, four-client p99 and SQL timeouts open | [Router](../crates/rustra-web/src/server.rs), [stream test](../crates/rustra-web/tests/transfer.rs), [decision](adr/0017-http.md), [new evidence](evidence/P18.07.md) |
| Stream latency, HTTP CPU work and PostgreSQL setup | P18.08 | fixes measured, incomplete comparison and stability pending | [Decision](adr/0018-latency.md), [lab](../tools/perf_lab.py), [profiling results](evidence/P18.08.md), [transaction contract](../examples/postgres-contract/src/transactions.rs) |
| P18.08 rerun, guarded SQL and HTTP dispatch | P18.08 | five rounds and two-hour soak complete, four-client p99 and seven SQL windows open | [Decision](adr/0019-dispatch-and-reservation.md), [outbox](../crates/rustra-outbox/src/lib.rs), [reference orders](../fixtures/reference/orders/src/commands.rs), [evidence](evidence/P18.08b.md), [long run](evidence/P18.08b/long.jsonl) |
| Four-client scheduling and WAL storage | P18.08 | isolated comparisons complete, combined run time-limited, dedicated-host confirmation open | [Runner](../tools/perf_focus.py), [report checks](../tools/perf_focus_report.py), [observations](evidence/P18.08c.md) |
| Hosted HTTP and PostgreSQL rerun | P18.09 | connection-local HTTP dispatch accepted, original WAL method retained, 170/170 qualified on one hosted VM | [Decision](adr/0020-connection-dispatch.md), [results](evidence/P18.09.md), [runner](../tools/perf_hosted.py), [report checks](../tools/perf_hosted_report.py), [workflow](../.github/workflows/performance-hosted.yml) |
| Compatibility and release | P19 | pending | local dry run and owner decision |
