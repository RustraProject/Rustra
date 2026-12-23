# Examples

Start with a local service or follow a guide to run a complete integration. Run these commands from the repository root. Stop a running example with Ctrl+C before starting another on the same port.

## Hello service

Serve a text response and a liveness route. [Read the handler](../../examples/hello/src/lib.rs) or follow the [quickstart](quickstart.md) for a step-by-step walkthrough.

```sh
cargo run --locked -p hello -- 127.0.0.1:8080
```

## Users API

The [users example](../../examples/users/src/lib.rs) keeps its records in memory. Start it in one terminal and create a user in another with a POSIX shell.

```sh
cargo run --locked -p users
```

```sh
curl -i http://127.0.0.1:8080/users \
  -H 'Content-Type: application/json' \
  -d '{"email":"a@example.test","name":"Sam"}'
curl -i http://127.0.0.1:8080/users/1
```

See [validation and errors](../../docs/http.md) for rejected input. The [API contract](../../docs/contracts.md) explains how to enable the reference UI and export clients.

## Services by capability

| Example | What to inspect | How to run |
| --- | --- | --- |
| [Controllers](../../examples/controllers/src/lib.rs) | Constructor injection and typed routes | [Composition](../../docs/composition.md) |
| [PostgreSQL](../../examples/postgres-contract/src/transactions.rs) | Committing and rolling back changes | [Local verification](../../docs/postgres.md) |
| [Storage](../../examples/storage-contract/src/main.rs) | Adapter contracts and cache consistency | [Storage tests](../../docs/storage.md) |
| [Protected API](../../examples/secure/src/main.rs) | Authentication and authorization | [Security](../../docs/security.md) |
| [Operations](../../examples/operations/src/main.rs) | Trace propagation across two services | [Observability](../../docs/observability.md) |
| [Messaging](../../examples/messaging/src/main.rs) | Outbox and delivery guarantees | [Reliable messaging](../../docs/messaging.md) |
| [Real-time rooms](../../fixtures/realtime/src/main.rs) | One journal across multiple transports | [Real-time service](../../docs/realtime.md) |

Use the disposable test environments described in the linked guides. Several integration suites create and remove test data.
