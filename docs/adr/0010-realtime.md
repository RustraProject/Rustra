# 0010. Share room state and own upgraded connections

Accepted for P14. See the [transport contract](../realtime.md).

## Context

HTTP, SSE, GraphQL, WebSocket and gRPC need the same ordering, tenant checks, identity, trace context and shutdown semantics. The P01 HTTP/1 listener deliberately owns its connection tasks. Its connection loop does not serve gRPC or upgraded WebSockets.

## Decision

Keep the room service and adapters together in `rustra-realtime`. The facade exposes separate, additive transport features. The transport modules depend on the domain and P05, P10 and P11. Core and web keep their original dependency graph. This is a tenant room application service. Applications using another domain can mount their own Axum routes alongside it.

Use one Axum router over a dedicated Hyper auto HTTP/1 and HTTP/2 listener. The P11 layer wraps both generated Tonic routes and HTTP. P05 protects REST and pre-upgrade failures. GraphQL and Tonic retain their own body and status formats. Each transport verifies the credential against P10's configured authority and calls the same checked operations. Keep verified claims in a caller, never the incoming bearer string.

Assign the sequence, append to bounded history and try sending to each admitted subscriber under one short synchronous lock. The same lock covers replay selection and live registration. This avoids separate tasks racing a replay with a new event. A per-socket acknowledgement makes the consumer's processing limit observable independently of OS send buffers. A full live queue evicts that consumer. A service epoch prevents cursor reuse after restart. The process owns the journal and subscriptions. Durable delivery across restarts belongs to a different contract.

Each connection has an owned Tokio task. Hyper's HTTP/2 executor uses the same task tracker as the WebSocket upgrade guards. The upgrade guard is reserved before returning the handshake. No producer task is needed for SSE or gRPC. The shutdown barrier seals the journal, drains or aborts connection tasks and waits for tracked work before returning. Embedders who call `router()` take responsibility for the listener and shutdown barrier themselves.

Use [protox](https://docs.rs/protox/0.9.1/protox/) and [Tonic's descriptor-set builder](https://docs.rs/tonic-prost-build/0.14.5/tonic_prost_build/struct.Builder.html#method.compile_fds) at build time only with gRPC. This keeps the checked-in proto authoritative and removes the external compiler prerequisite. A trial with platform-specific prebuilt compilers stalled downloading packages. Keep async-graphql's parser, derive and value crates on the same compatible release. Constrain psm to 0.1.27 to avoid a transitive build script dependency using syntax newer than Rust 1.85.

## Alternatives and costs

Independent listeners would duplicate auth and tracing and require coordination during shutdown. An unbounded channel or an awaited broadcast would permit one stalled peer to grow memory usage or stall other clients. A broker would add external infrastructure to an in-process replay contract. A per-room lock could improve scalability for many independent rooms. The current lock serializes short critical sections across rooms and keeps the ordering proof simple. Use P18 to measure contention before changing it.

GraphQL uses one authorized request snapshot and a lazy grouped aggregate for author counts. Aliases share it. This avoids a lookup per event and a cross-request identity cache. The query API is intentionally bounded to the retained history.
