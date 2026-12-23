# ADR 0008 – Optional data adapters and cache invalidation

Accepted for P12.

## Context

SQL migrations, document indexes, ephemeral data and search mappings have different failure modes. Applications must retain native APIs and be able to adopt one adapter without the other drivers. PostgreSQL already has a transaction boundary.

## Decision

Group MySQL, SQLite, MongoDB and OpenSearch under `rustra-storage` with separate optional dependencies. Keep local cache and the optional Redis transport in `rustra-cache`. Re-export independent features through `rustra`. Forward the PostgreSQL integration only when both sides are selected. SQLx 0.8.6 shares types with the existing PostgreSQL adapter. The example alone depends on SeaORM and Diesel. Pin the MongoDB driver and lock its internal macros at 3.3.0. Use the existing HTTP stack for OpenSearch. See [the capability matrix](../storage.md) for native access.

Cache values are opaque bytes. A bounded set of locks coalesces fills across clones. Redis checks a per-key generation during fills. Database commit precedes invalidation. Preserve the committed value if invalidation fails and expose the cache failure separately. The generated list service uses a 30-second TTL and reads through to its repository during outages.

## Consequences

The application owns schema changes and indexes. Raw operations retain engine semantics. Locks can serialize unrelated keys. Separate replicas can both load a cold key. Invalidation repair is local to a handle. A crash or remote writer can leave stale values until expiry. Critical state should be read from its authority or protected by durable invalidation. Offset paging requires unchanged data for repeatability. These trade-offs are exercised by [storage contracts](../../tools/storage.py) and [the generated service](../../tools/preset.py).
