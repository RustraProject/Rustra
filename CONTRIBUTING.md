# Contributing to Rustra

Use stable Rust with rustfmt and Clippy. The minimum compiler is 1.94.1. Run `cargo +1.94.1 test --locked --workspace --all-features` when changing dependencies or Rust syntax. Keep Cargo.lock under version control. Run `cargo xtask verify` at the repository root. Add `--offline` to Cargo commands or set `CARGO_NET_OFFLINE=true` after dependencies have been fetched.

Start from the earliest unfinished entry in [the plan](docs/PLAN.md). Write a failing scenario and a success case, implement a small change, and run the relevant package tests before the full suite. Update the example, docs, traceability and evidence in the same change. A skipped external service test leaves the requirement open. Keep test endpoints local and disposable. Use generated test data and never log secrets.

For generator changes run `cargo test --locked -p rustra-cli` and `python -B tools/cli.py`. The latter needs Docker, uses PostgreSQL 17.12 and shares compiled dependencies under `target/cli-apps`. See [CLI usage](docs/cli.md) and [the registry decision](docs/adr/0005-cli.md).

For authentication and policy changes run `python -B tools/security.py`. This builds the sample and a generated OIDC project, starts a loopback-only Keycloak realm and uses temporary service accounts and a synthetic browser user. The security job requires Docker. See [the security guide](docs/security.md) for role, audience and scope mapping.

For observability changes run `cargo test --locked -p rustra-observability`, `python -B tools/operations.py`, `python -B tools/dashboard.py` and `python -B tools/loki.py`. The three Python commands need Docker. They use isolated loopback services and disposable PostgreSQL, Keycloak, OpenTelemetry Collector, Prometheus tooling, Grafana, Alloy and Loki containers. See [the operations guide](docs/observability.md).

For storage changes run `python -B tools/storage.py --isolation`, `python -B tools/storage.py` and `python -B tools/preset.py --image`. The latter two use Docker, random loopback ports and disposable services. The combined preset also needs BuildKit. Never point the contract executable at an existing dataset. See [the adapter matrix](docs/storage.md) and [the storage decision](docs/adr/0008-storage.md).

For event or broker changes run `cargo test --locked -p rustra-events`, `cargo test --locked -p rustra-observability --test events`, `python -B tools/messaging.py` and `cargo xtask verify`. The [broker tests](docs/messaging.md) require Docker with Linux containers. They terminate their own worker process and stop and restart disposable brokers. Never use application infrastructure or data for this test.

For reference application changes run `python -B tools/reference.py` with Docker. This builds the examples and CLI, starts two PostgreSQL services and a mail sink, and tests both interruption points. Use `python -B tools/reference_policy.py` to check the external comparator boundary. Run `python -B tools/compare_users.py` separately for timed builds on an idle machine. See the [reference guide](docs/reference.md).

For gateway changes run `cargo test --locked -p rustra-resilience -p rustra-discovery -p rustra-http-client -p rustra-gateway -p gateway-example` and `cargo xtask verify`. The [gateway contract](examples/gateway/tests/contract.rs) uses ephemeral loopback sockets and an isolated registry file. The [external consumer](fixtures/gateway/Cargo.toml) checks that unrelated adapters stay optional. See the [gateway guide](docs/gateway.md).

For background services run `python -B tools/background.py` and `cargo xtask verify`. The [worker contract](docs/background.md) requires Docker with Linux containers. It provisions disposable PostgreSQL, MinIO and Mailpit and interrupts a dedicated child process to test recovery. Use the [standalone consumer](fixtures/background/Cargo.toml) for feature selection checks.

For protocol changes run `cargo test --locked -p rustra-realtime --all-features`, `python -B tools/realtime.py sse`, `python -B tools/realtime.py` and `cargo xtask verify`. The [real client suites](docs/realtime.md) use a disposable Keycloak realm in Docker and loopback sockets. Keep the dedicated SSE reconnect check independently runnable.

Before proposing changes, run `python -B tools/repository.py` with Python 3.11 or later. See [repository checks](docs/repository.md) for secret scanning and dependency review. Report sensitive issues as described in [SECURITY.md](SECURITY.md).

Unless explicitly agreed otherwise, contributions intentionally submitted for inclusion are offered under the same choice of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) as the project.

Keep contracts independent of their adapters. A new optional integration needs an isolated consumer, feature checks and a real integration job. Record dependency or compatibility changes in an ADR. Keep `publish = false` and do not publish artifacts or push changes without owner approval.

For changes to the measured paths follow the [performance runbook](docs/performance.md). Run the contract preflight before timing. Retain all repetitions, including requests that missed the schedule. Never use shortened runs to certify a release.
