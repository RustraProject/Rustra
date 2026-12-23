# Core concepts

A Rustra application is a Rust value. Register routes on an `App`, choose the capabilities your service uses, then bind a listener or pass the router to existing Axum code.

## Select features

For a project next to a checkout named `Rustra`, put the following dependencies in your application's Cargo.toml. Adjust the relative path if you keep the checkout elsewhere.

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["web"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

The `web` feature is enabled by default. Turning off defaults and choosing it explicitly makes the dependency boundary visible. Omitting it leaves the core without an HTTP server. The [crate manifest](../../crates/rustra/Cargo.toml) lists the available switches and their dependencies.

## Compose an application

Use the prelude for common methods and extractors. In a new binary crate, replace `src/main.rs` with this entry point. Run it with `cargo run` from that crate.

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

Use `App::into_router()` to hand the routes to an existing Axum application. For an explicit listener and shutdown signal, see [the hello binary](../../examples/hello/src/main.rs).

## Add capabilities

| Goal | Cargo features | Guide |
| --- | --- | --- |
| Check request bodies and return typed errors | `validation`, `macros` | [HTTP validation](../../docs/http.md) |
| Wire services and controllers | `di`, `macros` | [Dependency injection](../../docs/composition.md) |
| Publish an API contract | `openapi` | [OpenAPI](../../docs/contracts.md) |
| Persist a transaction | `postgres`, optionally `orm` | [PostgreSQL](../../docs/postgres.md) |
| Protect a router | `security` | [Security](../../docs/security.md) |
| Collect metrics and traces | `observability` | [Observability](../../docs/observability.md) |

## Own the lifecycle

The host checks plugin dependencies before starting work. A partially started plugin must tolerate shutdown. Use [configuration and lifecycle](../../docs/runtime.md) to plan startup, readiness and connection draining.
