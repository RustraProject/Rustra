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
| P01–P15 | rustra-test | active | TestApp and bounded responses in examples/users/tests. Shared clock and fixture tools pending |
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
| P16 | rustra-resilience | pending | two upstreams, failover, idempotency, queue limits |
| P16 | rustra-discovery | pending | two upstreams, failover, idempotency, queue limits |
| P16 | rustra-gateway | pending | two upstreams, failover, idempotency, queue limits |
| P15 | rustra-scheduler | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15 | rustra-batch | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15.02 | rustra-jobs | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15 | rustra-mail | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15 | rustra-storage | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P14.03 | [rustra-websocket](../crates/rustra-realtime/src/websocket.rs) | verified | [Socket tests](../fixtures/realtime/tests/protocols.rs) exercise heartbeat loss, abrupt close, tenant isolation, anti-spoofing and bounded slow consumer eviction |
| P14.02 | [rustra-sse](../crates/rustra-realtime/src/sse.rs) | verified | [sse_order_resume_and_release](../fixtures/realtime/tests/sse.rs) verifies two ordered IDs, disconnect cleanup, gap replay, live delivery and invalid cursors. [Independent evidence](evidence/P14.md#independent-sse-run) |
| P14.05 | [rustra-graphql](../crates/rustra-realtime/src/graphql.rs) | verified | [Query tests](../fixtures/realtime/tests/protocols.rs) validate depth, cost, expansion and one grouped author load across aliases |
| P15 | rustra-i18n | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15 | rustra-admin | pending | two workers, checkpoints, mail sink, tenant and field policy |
| P15 | rustra-notification | pending | two workers, checkpoints, mail sink, tenant and field policy |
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
| HTTP client | P16 | pending | deadlines and cancellation |
| Example services and Saga | P17 | pending | recovery tests |
| Load, memory, coverage and soak | P18 | pending | matched measurements |
| Compatibility and release | P19 | pending | local dry run and owner decision |
