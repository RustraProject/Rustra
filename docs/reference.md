# Reference applications

[Hello](../examples/hello/src/main.rs) needs no database. The [directory](../fixtures/reference/directory/src/main.rs) and [checkout](../fixtures/reference/orders/src/main.rs) are stand-alone consumers of the local framework. They use a [separate workspace](../fixtures/reference/Cargo.toml) with an independent lock. [ADR 0015](adr/0015-reference.md) records the consistency and deployment choices.

## Start with the executable checks

From the repository root, use Rust 1.94.1 or later, Python 3.11 or later and a running Docker engine with access to PostgreSQL 17.12 and Mailpit v1.27.8. Cargo needs registry access on first use. All test ports are loopback-only and dynamically allocated.

```sh
python -B tools/reference.py
cargo test --locked --manifest-path fixtures/reference/Cargo.toml --workspace --all-targets
```

The [runner](../tools/reference.py) builds the applications and CLI, creates disposable containers, injects per-run credentials and stops its children on exit. It injects failures only into isolated services created for the run. Do not copy its fault-injection SQL to a shared database. The public demo endpoints bind to loopback and send mail to a local capture server. Use dedicated empty databases for the manual examples. Python orchestrates the checks. The applications themselves are Rust binaries.

## Hello and gradual adoption

```sh
cargo run --locked -p hello -- 127.0.0.1:8080
```

A GET to `http://127.0.0.1:8080/hello` returns the text `Hello, Rustra!`. The liveness route is `/health/live`. For an [existing Axum application](../fixtures/reference/adoption/src/main.rs), keep its router and listener. Convert just the new Rustra routes with `App::into_router()` and nest them under a new prefix. No route moves implicitly.

```sh
cargo run --locked --manifest-path fixtures/reference/Cargo.toml -p adoption -- 127.0.0.1:8082
```

Check `/legacy` for the old response, `/v2/hello` for the new one and `/hello` for a 404.

## PostgreSQL directory

The application accepts three commands. `migrate` applies [versioned SQL](../fixtures/reference/migrations/0001_directory.sql). `export` prints the OpenAPI contract without opening a database. `serve` requires the schema and two distinct 64-character hexadecimal bearer credentials. The example uses two static credentials to keep the three comparison clients equivalent. Use the [security module](../crates/rustra-security/src/lib.rs) with an identity provider for real identities, revocation and token lifetimes.

The following commands use Bash. Set `DATABASE_URL` to an empty PostgreSQL database owned by the demo account.

```sh
export DIRECTORY_READER="$(openssl rand -hex 32)"
export DIRECTORY_WRITER="$(openssl rand -hex 32)"
export PORT=8081
mkdir -p target
manifest=fixtures/reference/Cargo.toml
cargo run --locked --manifest-path "$manifest" -p users-rustra -- migrate
cargo run --locked --manifest-path "$manifest" -p users-rustra -- export > target/directory.json
cargo run --locked --manifest-path "$manifest" -p users-rustra -- serve
```

In another terminal with the same credentials, submit a writer request and read the first page.

```sh
curl -i http://127.0.0.1:8081/users -H "Authorization: Bearer $DIRECTORY_WRITER" \
  -H 'Content-Type: application/json' -d '{"name":"Ada","email":"ada@example.test"}'
curl -i 'http://127.0.0.1:8081/users?page=1&size=20' -H "Authorization: Bearer $DIRECTORY_READER"
curl -fsS http://127.0.0.1:8081/openapi.json > target/directory-live.json
cargo run --locked -p rustra-cli -- api check --baseline target/directory.json --current target/directory-live.json
```

| Request | Contract |
| --- | --- |
| GET /openapi.json | Public OpenAPI 3.0.3 document. Startup verifies the registered Rustra operations against the export. |
| POST /users | Writer only. A nonblank name and valid sample address yield 201 and a public ID and name. Email is private and unique after normalization. |
| GET /users/{id} | Reader or writer. Unknown IDs return 404. |
| GET /users | Ordered by ID. One-based pages, 20 rows by default, maximum 100. |

The tests distinguish a missing credential (401), insufficient rights (403), malformed JSON (400), duplicate address (409), oversized body (413), wrong media type (415) and invalid fields or page bounds (422). The [shared data layer](../fixtures/reference/src/lib.rs) uses bound statements and an eight-connection pool. The Rustra implementation uses `Validated`, `Pagination`, `Created` and checked operation registration.

On Windows PowerShell, start a separate local directory from the repository root with `DATABASE_URL` already set. This generates temporary credentials only in the current shell. Use a second database if you already ran the Bash example.

```powershell
function New-DirectoryCredential {
    $buffer = New-Object byte[] 32
    $rng = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $rng.GetBytes($buffer) } finally { $rng.Dispose() }
    [BitConverter]::ToString($buffer).Replace("-", "")
}
$env:DIRECTORY_READER = New-DirectoryCredential
$env:DIRECTORY_WRITER = New-DirectoryCredential
$env:PORT = "8081"
cargo run --locked --manifest-path fixtures/reference/Cargo.toml -p users-rustra -- migrate
cargo run --locked --manifest-path fixtures/reference/Cargo.toml -p users-rustra -- serve
```

## Orders and inventory

Use two separate empty PostgreSQL databases. Set `ORDER_DATABASE_URL` and `STOCK_DATABASE_URL` in your shell. Start a local mail sink if one is not already available.

```sh
docker run --rm -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 axllent/mailpit:v1.27.8 --smtp-disable-rdns
```

Start the remote inventory service in a separate terminal. Its only database is the stock database.

```sh
DATABASE_URL="$STOCK_DATABASE_URL" PORT=8084 cargo run --locked \
  --manifest-path fixtures/reference/Cargo.toml -p order-service --bin order-service -- inventory
```

Start the coordinator in a third terminal. Both services run their own migrations. Omit `INVENTORY_URL` to run only the local workflow.

```sh
DATABASE_URL="$ORDER_DATABASE_URL" INVENTORY_URL=http://127.0.0.1:8084 PORT=8083 \
  RUSTRA_MAIL_PORT=1025 cargo run --locked --manifest-path fixtures/reference/Cargo.toml \
  -p order-service --bin order-service -- serve
```

```sh
curl -i http://127.0.0.1:8083/orders -H 'Content-Type: application/json' \
  -d '{"request_id":"local-1","sku":"book","quantity":2}'
curl -i http://127.0.0.1:8083/sagas -H 'Content-Type: application/json' \
  -d '{"request_id":"remote-1","sku":"withdrawn","quantity":1}'
curl -i http://127.0.0.1:8083/orders/remote-1
```

The local and remote inventories are independent. Each starts with five books. The local warehouse also has one pen. The remote warehouse has two units of a withdrawn product whose reservation succeeds but sale confirmation fails.

| Interface | Behavior |
| --- | --- |
| POST /orders | Returns 201 for a new local transaction. Atomic stock decrement, order and event insertion. Insufficient stock returns 409 and rolls back. |
| POST /sagas | Returns 202 after the durable initial commit. The worker claims a due step, calls inventory and records a new revision. |
| GET /orders/{id} | Reads the event projection. A first read may return 404 until projection catches up. The X-Cache header distinguishes hits and misses. |
| GET /dashboard | [HTML snapshot](../fixtures/reference/orders/src/dashboard.html) of projected orders, local stock, queued deliveries and dead letters. |
| GET /metrics | Prometheus metrics from the instrumented HTTP router. |

Reuse a request ID for the same operation and payload to retrieve the current result with 200. Switching quantity, SKU or workflow returns 409. IDs and SKUs accept 1–64 ASCII letters, digits, hyphens or underscores. Quantity must be between 1 and 100.

**Local transaction.** A SQL failure or outbox refusal rolls back the entire write. The row-level stock predicate prevents overselling. Two requests competing for the final unit produce one order. The notification worker sends to `customer@example.test` through the local SMTP sink. Inspect the mailbox at `http://127.0.0.1:8025`.

**Saga.** The coordinator never opens an inventory database connection. A remote step has a two-second timeout and a three-second database lease. The worker retries an uncertain result with the same ID. It advances only the revision it claimed. On restart use the original databases and the same inventory origin, or point the restarted coordinator at the replacement listener.

| Current state | Durable transition |
| --- | --- |
| pending | Reserve once. Advance to reserved or sold_out. |
| reserved | Confirm the sale. Advance to confirmed or compensating. |
| compensating | Release the reservation once and advance to cancelled. |

The test harness uses the explicit inventory flags `--interrupt-reserve` and `--interrupt-release` to exit with code 74 after committing a mutation and before sending HTTP acknowledgement. These flags are only for disposable tests. A remote outage leaves the order pending for retry. A business rejection triggers compensation. No cross-database atomic commit is implied.

**CQRS.** Commands write purchases. GET and dashboard state totals use the separate order_view projection. An event with a stale revision cannot overwrite a newer row. The terminal state update and notification enqueue share a transaction. The local cache stores immutable revisions for 30 seconds with a 128-entry limit. An inexpensive revision lookup selects the current cache key. The initial trace ID survives projection. SMTP delivery is at least once. After a sink failure, inspect pending work and dead letters before manually resending.

## Compare the three directory implementations

```sh
python -B tools/compare_users.py --jobs 5
```

Run on an idle host with enough space in the OS temporary directory. The [comparison harness](../tools/compare_users.py) prefetches locked dependencies and builds each package offline in a fresh source copy and empty output directory. It applies the same additional route in those temporary copies, repeats the HTTP tests, then deliberately compiles an invalid handler to capture the diagnostic. Raw output goes to `target/p17/comparison.json`. Use `--only users-rustra`, `--only users-axum` or `--only users-summer` with a distinct `--output` path to investigate a single implementation.

[Raw Axum](../fixtures/reference/axum/src/main.rs) and [Summer](../fixtures/reference/summer/src/main.rs) share the same plain handlers. Summer registers its web plugin and builds its application before finalizing the router. See the [Summer web API](https://docs.rs/summer-web/0.7.3/summer_web/) and [integration evidence](evidence/P17.md) for what the comparison measures. Summer's separate lock contains an unmaintained logging dependency. Keep the comparison isolated from application dependencies. The repository check reports [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) for that exact control and rejects its introduction into Rustra.
