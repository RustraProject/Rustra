# PostgreSQL and transactions

Enable `postgres` for `rustra::postgres::{Database, PoolPolicy, DataError}`. It is independent of the web runtime. Enable `orm` for Entity, query and transactional. Keep connection strings in the application's secret provider. Disable statement logging and avoid logging the underlying SQLx error. The facade uses [SQLx 0.8](https://docs.rs/sqlx/0.8.6/sqlx/) and keeps `Database::pool` available for direct use.

## Local verification

Run `python tools/postgres.py` from the root with a local Docker Engine. It creates a disposable PostgreSQL 17.12 container with a random password and an ephemeral loopback port. It never uses the application's DATABASE_URL. A service failure is an error. Rebuild metadata with `python tools/postgres.py --prepare` after changing static queries. The preparation database and runtime test database are separate. Check in the query JSON under examples/postgres-contract/.sqlx. Normal workspace builds default to SQLX_OFFLINE. Keep versioned migration files immutable after deployment.

[Static reads](../examples/postgres-contract/src/users.rs) use query_as! and checked offline metadata. Bound runtime operations, including the Entity methods, use query_as with FromRow. Their SQL is verified in the database contract run, not by the compiler. Missing rows yield None. Constraint failures, uniqueness conflicts, timeout and unavailability are separate errors.

## Entity conventions

See [repository.rs](../examples/postgres-contract/src/repository.rs). Use lowercase ASCII table and field identifiers, no schema qualification, and avoid SQL keywords. Derive Entity and sqlx::FromRow on a concrete named struct with exactly one key. Mark a generated key explicitly. Creation and update fields use BIGINT epoch milliseconds with defaults in the migration. Configure lengths on strings and back unique fields with a real database constraint. Keep domain rows separate from API response models.

Generated operations include insert, update, find_by_id, delete_by_id and page with a bounded limit, offset and a field-name allowlist. Each unique field generates find_by_FIELD and exists_by_FIELD. Ambiguous keys fail macro expansion. The query attribute accepts a single SELECT, a mutable connection as the first argument and contiguous PostgreSQL parameters in argument order. It returns a vector of rows. Use direct SQLx for more complex expressions, SQL containing literal dollar signs or driver-specific types.

## Transaction ownership

`Database::transaction` accepts Options and an async closure over an explicit Tx. Pass `tx.connection()` through all repositories in a unit of work. The transactional attribute changes the first argument from a Tx borrow inside the function to a Database borrow at the call site and uses default options. The [order example](../examples/postgres-contract/src/transactions.rs) covers both forms, including atomic outbox insertion. Message delivery belongs to P13.

- required joins the transaction and marks it rollback-only after failure even if the caller recovers.
- nested uses a savepoint. Releasing it leaves the change subject to outer rollback.
- requires_new acquires an independent connection. A saturated pool waits up to the acquisition timeout. Avoid conflicting locks across outer and inner units.
- Options bound the work body and select isolation and read-only mode. Pool acquisition and statements have separate deadlines. SQLx rolls back a dropped transaction. A commit error does not guarantee that it is safe to retry. Check the business outcome first.
