<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/svg/rustra-dark.svg">
    <img alt="Rustra" src="brand/svg/rustra.svg" width="264">
  </picture>
</h1>

Rustra is a modular Rust framework for backend services. Start with an HTTP application and opt into dependency injection, typed controllers, persistence, authentication, observability, messaging, real-time transports, background workers and an HTTP gateway. The public `rustra` crate also exposes an Axum router for integration with existing services.

**Development preview** · Rust 1.94.1+ · Edition 2024 · [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE)

This repository contains source and examples through P16. APIs can change. See the [capability ledger](docs/TRACEABILITY.md) for tested scope and the [dependency review](docs/repository.md) for the current dependency baseline. No release is approved for production deployment.

Read the [quickstart](site/content/quickstart.md), explore [examples](site/content/examples.md) or [run the documentation site](site/README.md).

## Run locally

Install stable Rust with Cargo, then run this command from the repository root. The hello example needs no credentials, database or Docker.

```sh
cargo run --locked -p hello -- 127.0.0.1:8080
```

In a second terminal run `curl -i http://127.0.0.1:8080/hello`. The response is HTTP 200 with content type `text/plain; charset=utf-8` and body `Hello, Rustra!`. `GET /health/live` returns 200 with body `ok`. Stop with Ctrl+C. Pass `127.0.0.1:0` for an automatically assigned port, then use the address printed by the server.

```rust
use rustra::prelude::*;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    App::new()
        .route("/hello", get(|| async { "Hello, Rustra!" }))
        .serve("127.0.0.1:8080")
        .await
}
```

See the [consumer manifest](examples/hello/Cargo.toml) and [routes](examples/hello/src/lib.rs). From a separate project, use a local path to `crates/rustra` and depend on Tokio with `macros` and `rt-multi-thread`. Use `default-features = false` for the core alone. Add `features = ["http"]` for routing and an HTTP server without the configuration loader. The default `web` feature includes HTTP, `Host`, settings and lifecycle management. Use `App::into_router()` to mount the routes in another Axum server or apply Tower layers. Use `serve_on` for a pre-bound Tokio listener and a shutdown future.

## Development

- [Configuration and lifecycle](docs/runtime.md)
- [Dependency injection and controllers](docs/composition.md)
- [HTTP validation and errors](docs/http.md)
- [PostgreSQL and transactions](docs/postgres.md)
- [Storage adapters, Redis, local cache, OpenSearch and ORM examples](docs/storage.md)
- [API contracts and generated clients](docs/contracts.md)
- [CLI, project templates and architecture checks](docs/cli.md)
- [Authentication, authorization, sessions and security testing](docs/security.md)
- [Observability, lifecycle probes and protected management](docs/observability.md)
- [Versioned events, transactional outbox and inbox, Kafka, RabbitMQ and NATS](docs/messaging.md)
- [Real-time rooms over HTTP, GraphQL, WebSocket, SSE and gRPC](docs/realtime.md)
- [Background jobs, schedules, batch imports, notifications, file stores and administration](docs/background.md)
- [HTTP client, discovery, deadlines, circuit breakers and gateway demo](docs/gateway.md)
- [Reference applications, gradual adoption, order recovery and the users comparison](docs/reference.md)
- [Reproducible performance measurements and stability checks](docs/performance.md)
- [Contributing and verification](CONTRIBUTING.md)
- [Implementation plan](docs/PLAN.md) and [coverage by capability](docs/TRACEABILITY.md)
- [Repository checks and dependency review](docs/repository.md)
- [Visual identity and logo downloads](brand/DESIGN.md)
- [Security policy](SECURITY.md)

## Verification

Run `cargo xtask verify` for the workspace and isolated consumers. Docker-backed integration jobs are listed in [CONTRIBUTING.md](CONTRIBUTING.md). Use [.env.example](.env.example) as an inventory of settings. Never commit credentials or runtime configuration.

## License

Rustra is available under either the [MIT license](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option. The SPDX expression is `MIT OR Apache-2.0`. Third-party dependencies retain their respective licenses. Cargo publication stays disabled.
