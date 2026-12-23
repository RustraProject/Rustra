# Storage, cache and search

Select features on the local façade. Each adapter can be used without the web stack. Run asynchronous calls on Tokio. The [independent consumer](../fixtures/storage/Cargo.toml) and [runnable contract](../examples/storage-contract/src/main.rs) show the two extremes.

```toml
[dependencies]
rustra = { path = "../Rustra/crates/rustra", default-features = false, features = ["sqlite", "cache"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use rustra::{cache::Cache, sqlite::Database};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::memory().await?;
    db.ready().await?;
    let cache = Cache::local("catalog", 128)?;
    cache.put("p1", b"Desk", Duration::from_secs(30)).await?;
    assert_eq!(cache.get("p1").await?.as_deref(), Some(&b"Desk"[..]));
    cache.invalidate("p1").await?;
    Ok(())
}
```

## Capability matrix

| Feature | Data model and access | Change management and consistency | Native access |
| --- | --- | --- | --- |
| [postgres](postgres.md) | SQLx, mapped entities and repositories | SQL migrations and transaction options. Post-commit invalidation with cache | `postgres::Database::pool` |
| [mysql](../crates/rustra-storage/src/lib.rs) | MySQL pool and bound SQL | Per-engine SQL migrations and InnoDB transactions | `mysql::sqlx`, `Database::pool` |
| [sqlite](../crates/rustra-storage/src/lib.rs) | One in-memory connection or a WAL file with four connections | Foreign keys, migrations and SQL transactions, one writer at a time | `sqlite::sqlx`, `Database::pool` |
| [mongodb](../crates/rustra-storage/src/mongodb.rs) | BSON insert, find-one and delete-one | Single-field ascending, unique or TTL indexes. Uses document operations | `mongodb::driver`, `Documents::collection` |
| [cache](../crates/rustra-cache/src/lib.rs) | In-memory bytes scoped to a handle and its clones | Bounded entries, expiry, explicit invalidation, shared load gate | `cache::Cache` |
| [redis](../crates/rustra-cache/src/redis.rs) | Shared bytes over a multiplexed connection | Millisecond expiry, atomic invalidation and generation check, reconnect and outage policies | `redis::driver`, `Cache::client` |
| [search](../crates/rustra-storage/src/search.rs) | OpenSearch text match, stored JSON and ordered pages | Explicit mapping, refresh on writes, no cross-resource transaction | `search::reqwest`, `Index::client` and `Index::url` |

### SQL and existing applications

Use `mysql::Database::connect(url, 4).await?`, `sqlite::Database::memory().await?` or `sqlite::Database::file(path).await?`. Use a private database URL with certificate verification for remote connections. Pass bound values through the pool. Acquiring a connection and checking readiness have three-second limits. SQLite also has a two-second busy timeout. A transaction closure receives the native mutable connection and has 15 seconds to complete. Errors roll back. A commit error reports an unknown outcome. Reconcile it before retrying. Migration duration, transaction finalization and raw statements need deployment-specific deadlines.

Keep engine-specific SQL in separate migration directories. Load one [SQLx Migrator](https://docs.rs/sqlx/0.8.6/sqlx/migrate/struct.Migrator.html) and call `db.migrate(&migrations).await?` during deployment. The example runs each set twice. Keep DDL out of MySQL business transactions because of [implicit commits](https://dev.mysql.com/doc/refman/8.4/en/implicit-commit.html). Apply a forward migration to repair a failed schema change.

The [adoption example](../examples/storage-contract/src/sql.rs) gives [SeaORM](https://docs.rs/sea-orm/latest/sea_orm/struct.SqlxSqliteConnector.html) a cloned pool. A [Diesel connection](https://docs.diesel.rs/2.3.x/diesel/sqlite/struct.SqliteConnection.html) opens the same file on a blocking worker, sees the SeaORM insert, then writes a row visible through SQLx. The example verifies the row after a rollback. Connections share committed data. They have separate transaction state. Neither ORM is a runtime dependency of the façade.

### Cache consistency

Use `Cache::local(namespace, capacity)` or `Cache::redis(namespace, url, Outage::Strict)`. Redis connects lazily. Probe required dependencies with `ready().await`. Use a private authenticated Redis endpoint and TLS for remote traffic. The adapter needs PING, MGET and EVAL with permissions for GET, [SET with PX](https://redis.io/docs/latest/commands/set/), DEL, INCR and PEXPIRE. Reserve the key family `rustra:{namespace:key}` and its `:v` suffix. Keep namespace and key at 1–128 ASCII letters, digits, dots, underscores or hyphens. Include the deployment, tenant and query scope as needed. Keep secrets out of keys.

* Store values up to 1 MiB with TTL from 1 ms through 24 hours. Redis truncates fractional milliseconds. The local store evicts an entry with the earliest expiry when full.
* Use `get_or_load(key, ttl, loader)` to read through the cache. Clones share 64 lock stripes. Requests on the same stripe wait up to 15 seconds. One successful fill serves waiting readers of the same key. Loader failures leave a miss. Limit loader work to ten seconds and avoid re-entering this cache from a loader. Independent processes can run concurrent loads.
* Redis reads the value and generation together. A Lua script stores a fill only if the generation still matches. Invalidation removes the value and increments a marker for 60 seconds. A racing reader can still receive its own result. Avoid external writes and eviction of generation markers when relying on this guard.
* Each Redis command, including lazy connection setup, has a 750 ms limit. `Outage::Strict` surfaces cache errors. `Outage::Bypass` lets a read-through call use its loader if the cache cannot be read and return the source value if the fill fails. Explicit operations still report errors. During an outage repeated calls may reach the source. Size source pools accordingly.
* With `postgres` + `cache`, call `Cache::transaction` and inspect both the database result and `Committed::invalidation`. Only a successful commit triggers invalidation. Handle an invalidation failure separately and never replay a committed write to fix the cache. For other engines invalidate after a successful transaction. The [executable example](../examples/storage-contract/src/caching.rs) tests both commit and rollback.
* A failed Redis invalidation is remembered and retried before later reads or fills of that key on the same handle. At more than 1,024 pending keys, cache access fails closed until the handle is replaced. Reconcile the keys or rotate the namespace first. Lost processes, cancellation between commit and invalidation and other clients may leave stale values until expiry. Use an application-level durable retry mechanism when the invalidation must survive those failures.

### Documents and search

Connect with `mongodb::Documents::connect(url, "catalog", "products").await?` and direct `mongodb://` hosts. The build omits DNS SRV resolution. The pool allows 16 connections with three-second connection and selection limits and a five-second operation timeout. Use typed BSON filters. Create [indexes](https://www.mongodb.com/docs/drivers/rust/current/indexes/) during deployment with `index("sku", true, None)` or `index("expires", false, Some(duration))`. The latter expects a BSON date and whole seconds. A zero TTL uses an absolute expiry date. The server cleans up asynchronously. Duplicate inserts and conflicting index definitions return `StorageError::Conflict`.

Use `search::Index::new(url, "catalog-v1")` against a trusted private endpoint. Supply a configured TLS client with sensitive authorization headers, no automatic redirects and an explicit proxy policy via `with_client` for authenticated deployments. Keep credentials out of URLs. Run `ensure().await?` to [create the index](https://docs.opensearch.org/latest/api-reference/index-apis/create-index/) or check its strict mapping. Use a new versioned index and reindex for incompatible mappings. The record ID is a keyword, text is searchable and the JSON object in `fields` is stored without indexing. A write waits for refresh. Requests have an eight-second timeout and responses are limited to 8 MiB.

`page("chair", 0, 20)` returns a total and hits sorted by descending score then ascending ID. Pages accept 1–100 results within a 10,000-result window. Timeouts and shard failures reject a partial page. Ordering is stable over unchanged data. Concurrent writes can move results between requests. Use [point-in-time pagination](https://docs.opensearch.org/latest/search-plugins/searching-data/paginate/) through the native client when a fixed snapshot is needed.

## Run the contracts

```sh
cargo test --locked -p rustra-cache -p rustra-storage --all-features
python -B tools/storage.py --isolation
python -B tools/storage.py
python -B tools/preset.py --image
```

Use `--engine sqlite`, `redis`, `mysql`, `mongodb` or `search` with the storage runner to narrow a run. SQLite uses a temporary file. The other engines require Docker with Linux containers. The harness binds random loopback ports, uses throwaway credentials and disables the OpenSearch security plugin only for its disposable single node. The Redis test also starts PostgreSQL and pauses the Redis container. The [combined preset](cli.md) adds Keycloak and optionally builds and runs a release image. The test scripts own their data. Do not run the contract executable against an existing application database.
