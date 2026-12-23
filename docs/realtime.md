# Real-time room service

The [independent consumer](../fixtures/realtime/Cargo.toml) uses a renamed path dependency with defaults disabled. Enable `realtime` for the HTTP journal alone. Add any combination of `sse`, `websocket`, `graphql` and `grpc`. Each includes the shared service, security and telemetry. The web and core profiles exclude this service.

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["sse", "websocket", "graphql", "grpc"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread", "signal", "net"] }
```

See the [complete listener example](../fixtures/realtime/src/main.rs). Set `RUSTRA_ISSUER` to an HTTPS issuer whose access tokens use audience `rustra-api`. Run the following from the Rustra repository.

```sh
cargo run --locked --manifest-path fixtures/realtime/Cargo.toml --all-features --bin rooms
```

The example binds to loopback port 8080. Terminate TLS at a trusted proxy for external clients. Forward authorization and trace context, enable HTTP/2 upstream for gRPC and WebSocket upgrade for HTTP/1.1 and disable proxy buffering for SSE. Pass a shutdown future to `Gateway::serve`. It owns this listener. The host can instead mount `Gateway::router()` and must then call `Rooms::shutdown()` before draining its own listener. Finish telemetry after the server returns.

## Domain and access

A configured room is a tenant. The example provisions `a` and `b`. Use a unique ASCII alphanumeric name of 1–64 bytes, also allowing hyphens and underscores. Every client sends exactly one `Authorization: Bearer <access-token>` header or the corresponding lowercase gRPC metadata. Use a client supporting custom headers, such as Fetch streaming or a native WebSocket client. The example accepts no query-string credentials. Browser EventSource and WebSocket constructors cannot set this header directly.

P10 verifies token issuer, signature, audience and lifetime. A read requires the `records` scope and a matching `tenant` claim. A publication also requires the `writer` role. A server-verified subject supplies the author. Tenant and author cannot be reassigned in a message. The service checks expiry during idle streaming and writes. Existing subscriptions use the verified claims until expiry. Deploy short-lived access tokens when early revocation matters.

Each room keeps the newest 64 messages, at most 128 registered subscriptions and an eight-message live queue per subscription. Messages contain 1–4096 bytes of nonblank UTF-8 text. Publication and registration are serialized. IDs are `<32 lowercase hex epoch>.<room>.<decimal sequence>`, with sequence starting at 1 per room. Compare IDs as opaque strings for equality. The epoch changes for each new service. The queue retains references to events. No journal data survives a restart. Multiple replicas require affinity to the same process for this contract.

P11 returns `x-trace-id` and `x-request-id` and accepts valid W3C `traceparent`. Each event retains the publisher's trace ID. A WebSocket publication uses the upgrade trace. The transport span measures through response headers. For a live stream, use event IDs and publisher traces to correlate later deliveries. A subscriber's request trace can differ from a publisher's trace.

## HTTP and SSE

Use `POST /rooms/a/messages` with JSON `{"text":"hello"}` for a 201 event. `GET /rooms/a/messages` returns the retained messages in ascending order. HTTP failures include P05's `code`, `message` and `trace_id`. Missing credentials return 401 and an access denial returns 403.

Use `GET /rooms/a/events` for a one-way `text/event-stream`. A wire event looks like this, followed by a blank line.

```text
event: message
id: b1219d67a6044c44bfff844e11ac9db9.a.2
data: {"id":"b1219d67a6044c44bfff844e11ac9db9.a.2","room":"a","author":"subject","text":"hello","trace_id":"4bf92f3577b34da6a3ce929d0e0e4736"}

```

Parse complete frames across arbitrary HTTP chunks. Ignore keep-alive comments. Save the ID after processing each complete event. See the [SSE wire format and Last-Event-ID definition](https://html.spec.whatwg.org/multipage/server-sent-events.html#the-last-event-id-header).

- Without a cursor, the stream begins at the next publication.
- To resume, send one `Last-Event-ID` header using the saved ID. The service atomically captures the retained suffix strictly after that event and registers for live traffic. It delivers that suffix before live messages. A cursor at the latest event waits for new traffic.
- A malformed, duplicate, foreign-room or future ID returns 400. A prior epoch or a gap larger than the retained window returns 410. Fetch history again and resume from its last ID. The cursor itself may have rolled off when all later events are still available.
- Disconnect or cancellation drops the subscription. Queue overflow ends the stream. Reconnect from the last fully processed ID, refreshing expired credentials if necessary. Account for replay when a client crashes before persisting its cursor.

## WebSocket

Upgrade `GET /rooms/a/ws` with a bearer header. A socket subscribes to one room's future events. Send a text frame `{"text":"hello"}` to publish. Every subscriber, including the writer, receives the same JSON event as HTTP. Acknowledge each received event with `{"ack":"<received id>"}` before the server delivers the next one. This bounds unconfirmed work even when transport buffers absorb writes. There is one outstanding delivery plus eight queued deliveries. Overflow evicts that peer with close code 1013. A blocked send has a one-second timeout. The protocol is live only. Use HTTP history to recover after disconnect.

Answer the server's ping every three seconds with a matching pong before the following tick. A missed heartbeat closes with 1001. Abrupt transport loss removes membership on read or write failure. Binary frames are unsupported (1003). Malformed commands and invalid acknowledgements close with 1007. A forbidden write or expired identity closes with 1008. The maximum incoming message and frame size is 32 KiB.

## GraphQL

Send one JSON request to `POST /rooms/a/graphql`. The subscription transports are SSE, WebSocket and gRPC. The GraphQL endpoint exposes a query and mutation.

```graphql
query { messages { id text traceId author { subject messageCount } } }
mutation { publish(text: "hello") { id traceId } }
```

`previous` walks backwards within the request snapshot. Message counts refer to the same retained room history. Author aggregates load in a single grouped pass on first use and are shared across aliases. Requests never share this cache. The [schema limits](https://docs.rs/async-graphql/7.0.16/async_graphql/struct.SchemaBuilder.html) enforce depth 4 and cost 512. A list costs one plus 64 times the child cost. A publication costs 64 plus selection cost. A 32 KiB body limit, recursion bound of 16 and budget of 1,024 expanded selections constrain validation. Introspection is disabled. Read `errors[].extensions.code` for `query_depth`, `query_cost`, `query_limit`, `invalid_query` or domain errors. A GraphQL execution error can arrive with HTTP 200.

## gRPC

The [proto](../crates/rustra-realtime/proto/rooms.proto) generates the Rust client at `rustra::grpc::rooms_client::RoomsClient`. Use the same endpoint over HTTP/2. `Publish` is unary. `Next` waits for one event. `Watch` streams server messages. Both reads accept an optional `after` cursor with the same replay rules as SSE. Drop the streaming response to cancel. No separate forwarding task is started.

Use `tonic::Request::set_timeout` before sending. The server applies the [gRPC timeout](https://github.com/grpc/grpc/blob/master/doc/PROTOCOL-HTTP2.md) at the request boundary and carries the absolute deadline across body polls. The default is one hour, capped at 24 hours for explicit timeouts. Zero expires immediately. Invalid metadata returns INVALID_ARGUMENT. The server returns DEADLINE_EXCEEDED. A Tonic Channel can cancel a unary request locally before that response arrives and report CANCELLED. The wire test uses the same generated client on Hyper HTTP/2 with a separate, longer local watchdog to inspect the server response. Missing or invalid authentication maps to UNAUTHENTICATED, access denial to PERMISSION_DENIED, a replay gap to OUT_OF_RANGE, saturation to RESOURCE_EXHAUSTED and shutdown to UNAVAILABLE.

## Shutdown and checks

The server stops accepting connections, seals the service, wakes idle receivers and sends a 1001 WebSocket close where possible. HTTP/1.1 and HTTP/2 connections drain for up to five seconds. On timeout it cancels outstanding tasks, joins connections, waits for tracked work and returns a timeout error. The shutdown tests keep transports open during this sequence.

```sh
cargo test --locked -p rustra-realtime --all-features
python -B tools/realtime.py sse
python -B tools/realtime.py
cargo xtask verify
```

The [network harness](../tools/realtime.py) uses Docker, synthetic clients, an isolated P10 Keycloak realm and real loopback sockets. It fails on missing prerequisites. The [SSE suite](../fixtures/realtime/tests/sse.rs) is independently runnable. The [protocol suite](../fixtures/realtime/tests/protocols.rs) supplies concrete client examples. See [ADR 0010](adr/0010-realtime.md) for the architecture and [P14 evidence](evidence/P14.md) for local results.
