# HTTP gateway and resilience

The [catalog example](../examples/gateway/src/main.rs) binds a Rustra server to loopback. Demo mode starts two additional HTTP services on ephemeral ports, resolves their names using the operating system and forwards a fixed public route.

```sh
cargo run --locked -p gateway-example -- --demo
```

Open a second terminal and repeat the catalog request.

```sh
curl -i http://127.0.0.1:8090/ready
curl -i http://127.0.0.1:8090/v1/catalog
curl -i http://127.0.0.1:8090/v1/catalog
```

With both peers ready, the catalog responses alternate between `catalog-a` and `catalog-b`. Ctrl+C stops the listener, cancels the refresh loop and shuts down telemetry. Only the demo creates upstream services.

## Use existing services

Without the demo flag, set `RUSTRA_UPSTREAMS` to a comma-separated list such as `http://catalog-a:8080,http://catalog-b:8080`. These names must resolve in the deployment network. Each service must expose `GET /ready` and `GET /items`. For example, on PowerShell with services on ports 9001 and 9002, run

```powershell
$env:RUSTRA_UPSTREAMS = "http://localhost:9001,http://localhost:9002"
cargo run --locked -p gateway-example
```

For dynamic membership, set `RUSTRA_GATEWAY_REGISTRY` to an absolute, deployment-owned JSON file. It takes precedence over `RUSTRA_UPSTREAMS`. A mounted registry can contain

```json
["https://catalog-a.internal:8443", "https://catalog-b.internal:8443"]
```

The example refreshes every five seconds. Replace the file atomically. Use a protected mount and limit filesystem writes to the deployment controller. Keep origins, DNS, registry paths and network policy under operator control. Use HTTPS for untrusted network segments.

## Select modules

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["gateway"] }
```

| Feature | API | Includes |
| --- | --- | --- |
| `resilience` | `Budget`, `Deadline`, `Bulkhead`, `Circuit` | Tokio concurrency and time |
| `discovery` | `Discovery`, `Endpoint` | OS resolver and file registry |
| `http-client` | `http_client::Client`, `Limits`, `CancellationToken` | Discovery and a pinned reqwest client |
| `gateway` | `Gateway`, `Config`, `Route`, `Access`, `Replay` | All three modules, web, security and observability |

The [standalone consumer](../fixtures/gateway/Cargo.toml) compiles without the default Rustra features. No database or broker is needed.

## Create and mount a gateway

1. Configure one pool per logical service using `Discovery::hosts` or `Discovery::registry`. An origin must be HTTP or HTTPS with a hostname or IP and optional port. Credentials, paths beyond the root, query strings, fragments, unspecified addresses and multicast addresses are rejected. The registry is limited to 32 KiB and discovery to 32 distinct origin and socket pairs. DNS resolution uses the host's address selection including IPv4 and IPv6. Refresh cadence is application-defined, independent of DNS TTL.
2. Provide exact `Route` entries for each method and public path. Specify the upstream path, access and replay policy separately. Paths must begin with a slash and contain only static ASCII segments. Dot traversal, parameters, wildcards, absolute URLs and duplicates are rejected at startup. Query strings are passed to the fixed upstream path with an 8192-byte limit. Host, scheme and port always come from the selected peer.
3. Build `Config` and call `Gateway::new(config, telemetry.clone()).await`. Startup resolves and probes the endpoints. Mount `gateway.router()` using `rustra::web::App::new().merge(router)`. Merge separate routers for independent pools and disjoint public paths.
4. For protected routes, apply P10 authentication and authorize the corresponding method and route in its policy registry. Wrap the final router with `telemetry.instrument(router)` for inbound spans and request metrics. The [example](../examples/gateway/src/main.rs) shows a public route. The [integration test](../examples/gateway/tests/contract.rs) demonstrates role and expiry checks with an explicitly installed test identity.
5. Own the `gateway.maintain(period, stop)` future and cancel its token when shutting down. Use `refresh().await` for one refresh. Periods range from 100 ms through one hour. Concurrent refresh attempts return `RefreshBusy`. An invalid file, lookup failure or discovery timeout leaves the last snapshot intact. Application readiness can call `ready()`. The `status()` snapshot is for trusted operational code and includes internal addresses.

## Time, health and load

The [resilience policies](../crates/rustra-resilience/src/lib.rs) use a monotonic clock. For the demo, the overall deadline is three seconds and the attempt limit is one second. A maximum of two attempts includes the initial one. The first retry waits 50 ms. Subsequent waits double when a larger attempt count is configured. A wait that cannot fit in the remaining budget is skipped. The deadline covers queueing, input extraction, retries and response body reads. Each attempt is clamped to the remaining budget. The maximum policy accepts 8 attempts and a five-minute total.

Round robin considers healthy peers with a usable circuit. A retry tries the next eligible address. One health GET per candidate runs concurrently on refresh under the attempt deadline, with at most 32 probes per gateway. Only successful 2xx checks mark a peer healthy. Clients and passive circuit state survive refresh for retained endpoints.

A circuit counts transport errors, timeouts, invalid or oversized upstream responses and server errors. Success resets the failure count. At the configured threshold it opens. After cooldown one trial may run. A successful trial closes it. A failure restarts cooldown. Dropping the trial allows another probe and stale completions cannot reset a newer circuit. A successful health check alone cannot close a tripped circuit.

The demo admits 32 active requests and 16 waiters. Admission happens before body collection. All attempts and backoff hold the same slot. Extra arrivals receive 503 immediately. `active()` and `waiting()` expose pool usage. Client disconnects or cancellation release the slot. Insert a `CancellationToken` into request extensions for explicit cancellation. The bounded Rustra listener also limits concurrent connections independently.

Bodies are buffered with configurable request and response ceilings of up to 16 MiB each. The demo uses 1 KiB inbound and 1 MiB outbound. Size the pool with the memory cost of both bodies, pending headers and transport buffers in mind. Use the [file adapters](background.md) for large object streams.

## Replay contract

- GET, HEAD and OPTIONS can retry on transport failure, attempt timeout and HTTP 502, 503 or 504. A response carrying Retry-After is returned to the caller.
- POST, PUT, PATCH and DELETE are single-attempt under `Replay::SafeOnly`, even when the caller supplies a key.
- Choose `Replay::SharedIdempotency` only if all replicas durably deduplicate by operation, principal or tenant and key, validate the original payload, and return a consistent outcome for replays. The gateway requires exactly one key of 1–128 ASCII letters, digits or `._:-` for a write retry. A missing key leaves one attempt. Malformed, duplicate or connection-nominated keys return 400 before dispatch.
- The gateway cannot undo a write already committed by a remote service. The [test service](../examples/gateway/tests/support/mod.rs) commits before returning a simulated 503 and shares an in-memory ledger only for the lifetime of that test.

## Header, identity and trace boundaries

The gateway copies only Accept, Accept-Language, Content-Type, Content-Encoding, If-Match, If-None-Match and If-Modified-Since, plus a validated key on explicitly keyed routes. Connection-nominated headers are excluded. More than 96 headers or 32 KiB of field names and values returns 431. Client authorization, cookies, forwarding metadata, identity headers and baggage are dropped. P11 creates a client span per exchange and injects its W3C context. No raw bearer tokens are sent to upstreams. Public routes omit identity. Protected routes require a live P10 Identity. An optional required role must match. Only a validated subject and optional tenant are encoded into `x-rustra-subject` and `x-rustra-tenant`. Restrict access to upstream listeners so untrusted callers cannot supply those headers directly.

The response allowlist is Content-Type, Content-Encoding, Content-Language, ETag, Last-Modified and Retry-After. The gateway sets no-store and nosniff. Redirects are never followed, and Location, Set-Cookie and upstream debugging headers are withheld. The HTTP adapter disables proxy discovery, automatic retries, content decoding and redirect following. Standalone callers are responsible for their own application header policy.

| Outcome | HTTP status |
| --- | --- |
| Unknown route or unsupported method | 404 or 405 |
| Missing or expired identity, insufficient permission | 401 or 403 |
| Invalid key, excessive input, oversized query or headers | 400, 413, 414 or 431 |
| Caller cancellation when a response can still be sent | 408 |
| Unavailable transport, oversized upstream response | 502 |
| Full bulkhead or no eligible peer | 503 |
| Attempt or total deadline exhausted | 504 |

Ordinary upstream responses retain their status. See [ADR 0014](adr/0014-gateway.md) and [verification evidence](evidence/P16.md).
