# ADR 0014 · Bounded HTTP forwarding and service membership

Accepted for P16. The [gateway guide](../gateway.md) describes the runtime and deployment contract.

## Context

A gateway needs one authority for routing, replay, resource budgets and trust boundaries. DNS membership can change between calls. A timed-out write may have committed even if the caller receives no response. A process-local duplicate guard at the edge cannot guarantee consistency across downstream replicas.

## Decision

Expose four optional features. Keep concurrency and circuit state independent of networking. Resolve a bounded list of configured HTTP origins through the platform resolver, optionally reloading a deployment-owned file. Build one pinned HTTP/1 client per origin and resolved address. Preserve Host and TLS name verification. Disable system proxies, redirects, automatic transport retries and automatic decoding. The gateway chooses methods, upstream paths, role requirements, retry eligibility and headers explicitly.

Share one bulkhead per gateway clone group, including queued time, body reads, all attempts and backoff. Each operation has one monotonic deadline. A per-attempt timer is clamped to it. Bound both bodies before forwarding or replay. Probe each candidate once per refresh with a separate bounded set of tasks. Swap the peer list after discovery and probing. Reuse clients and circuit state for unchanged endpoints. Keep readiness and passive request failures separate. Health success alone cannot reset a tripped circuit.

Use P10's validated Identity extension on protected routes. Generate identity headers from validated claims and delegate trace propagation to P11. Require a deployment-owned, shared downstream deduplication contract before replaying a keyed write. Leave unkeyed writes single-attempt.

## Consequences

The application owns the refresh loop and shutdown signal. A failed discovery operation preserves the previous membership. A successful discovery with no healthy peers yields an unavailable gateway. Administrative discovery data and the network path to upstreams are trusted. A local file update must be atomic.

Buffering is appropriate for small request and response payloads. Large file streams and protocol upgrades are separate transports. Cancelled or timed-out requests release local admission slots but may still run remotely. The caller must provision downstream capacity and preserve deduplication state. Process-local circuit and load state reset when the gateway restarts. No central registry server or public DNS service is required by the example.
