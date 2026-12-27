# Rustra CLI

Use Rust 1.94.1 or later. Build the local executable with `cargo build --locked -p rustra-cli`. Use `target/debug/rustra` or `target\debug\rustra.exe` on Windows. The commands below assume this directory is on PATH. The workspace remains unpublished.

## Start a project

```sh
rustra new tiny-service --dry-run --json
rustra new tiny-service
cd tiny-service
rustra generate resource product
cargo test
cargo run -- --ephemeral
```

Open the printed loopback address at `/hello`. Send a JSON object such as `{"name":"Desk"}` to `POST /products` and list the first 100 rows with `GET /products`. Blank or oversized names yield 422. Memory storage is local to one application instance. Without `--ephemeral`, the server reads `application.toml`, optional `application-dev.toml` and environment overrides such as `RUSTRA__SERVER__PORT`.

| Option | Effect |
| --- | --- |
| `--template minimal` | Default service with an explicit hello endpoint |
| `--template modular` | Adds a welcome feature with a declared dependency on hello |
| `--template enterprise` | Includes protected OpenAPI when OIDC is enabled, liveness at `/health/live` and readiness at `/health/ready` with a live query when PostgreSQL is selected |
| `--openapi` | Serves the project's OpenAPI 3.0 document at `/openapi.json`. This explicitly enables public documentation on projects without an auth preset |
| `--database postgres` | Adds SQLx, Rustra ORM, pooled state and explicit migrations |
| `--cache redis` | Adds Redis-backed list caching and requires `REDIS_URL` on startup |
| `--auth oidc` | Enables scope and role enforcement |
| `--docker` | Adds the application Dockerfile, container manifest and ignore rules. With no dependencies, Compose can build and run the app itself |
| `--no-auto-start` | Keeps the selected Compose services but disables automatic startup on a debug run |
| `--framework PATH` | Overrides the compiler's local workspace path. PATH contains `crates/rustra` |
| `--name NAME` | Supplies a lowercase Cargo package name independently of the output directory |

The local manifest contains an absolute path. Update the path when moving the Rustra workspace. Use `rustra new "سرویس نمونه" --name demo-service` for directories that cannot serve as package names. An existing unmanaged directory must be empty. Redis and OIDC can be enabled separately or together.

## Create a project in RustRover

1. Build the CLI from this checkout. Install [Rustra for RustRover 0.3.0](https://github.com/RustraProject/rustra-intellij/releases/tag/v0.3.0) in RustRover 2026.3.x using **Settings → Plugins → Install Plugin from Disk**. Select the plugin ZIP without unpacking it.
2. In **Settings → Tools → Rustra**, choose the executable and the framework checkout. Click **Test Connection**. If the preview asks for a newer CLI, rebuild it and check the executable path.
3. Select **New Project → Other → Rustra**, choose an empty directory and pick Minimal, Modular or Enterprise. Select integrations. Leave **Start local services on cargo run** enabled for automatic startup.
4. Click **Preview Files**. Review the paths and click **Create**. The preview hides private values. Run `cargo run` from the generated project root.

**Dockerfile** controls whether you can package the application as an image. Selecting PostgreSQL, Redis or OIDC creates `compose.yaml` even with **Dockerfile** unchecked. Clear the startup checkbox to manage those services yourself. This is equivalent to passing `--no-auto-start`.

## Local development

Every project gets a private `.env` and a shareable `.env.example`. Creation generates independent credentials and selects available host ports for the requested dependencies. Check the private file for the assigned ports. The API listens on 127.0.0.1:8080 by default. Change the server port in application.toml or set `RUSTRA__SERVER__PORT` to run multiple APIs at once.

| Selection | What happens when you run `cargo run` |
| --- | --- |
| No database, cache or issuer | Starts the application directly, even with OpenAPI or the Dockerfile option |
| PostgreSQL | Starts a local database with a project-specific data volume |
| Redis | Starts a password-protected cache |
| OIDC | Imports a local Keycloak realm and waits for discovery to become available |

Combine the presets as needed. For any external dependency, start Docker with Compose v2 supporting `up --wait`. Run `cargo run` from the generated project root. Only the selected dependencies are launched. Ports are bound to loopback. The first run may need to download images. The wizard and CLI preview never start containers.

The application reads this project's .env only in debug builds. An explicit process variable takes precedence, including an empty value. A service whose URL or issuer is supplied in the process environment is managed externally. Set `RUSTRA_DEV_COMPOSE=0` to disable all automatic starts. Run `docker compose up -d --wait` to start them manually. Use `docker compose ps` to inspect the local stack and `docker compose down` when done. Stopping the API alone leaves these containers available for the next run. Database migrations remain explicit.

On another machine, copy `.env.example` to `.env` and replace each placeholder with a unique random hex value. Use different port numbers for overlapping stacks. The production binary reads process variables, uses the production configuration profile and never launches Compose. Do not copy development credentials into a deployment.

If startup fails, run `rustra doctor` from the new project directory. Check `docker compose ps` for unhealthy services. If a local port is occupied, change its `RUSTRA_LOCAL_*_PORT` value in `.env` and restart the stack. The generator preserves existing secrets on repeated runs. Projects generated before this feature keep their original startup code. If you already depend on an older local checkout, read the [service upgrade notes](adr/0012-dependency-baseline.md) before updating the path.

## Generate the combined service

```sh
rustra new user-service --database postgres --cache redis --auth oidc --openapi --docker
cd user-service
rustra generate resource product
rustra doctor
cargo test
cargo run -- --migrate
cargo run -- --ephemeral
```

The generated .env supplies `DATABASE_URL`, `REDIS_URL`, `RUSTRA_OIDC_ISSUER` and `RUSTRA_OIDC_AUDIENCE` locally. Set these variables explicitly for external services. Use a private Redis endpoint and give each deployment its own database or namespace. The generated list handler caches JSON under `rustra:{user-service:product.list}` for 30 seconds. A successful insert invalidates that key after the database acknowledges the write. A Redis outage falls back to the source. Read-only schema imports bypass the list cache. Memory-only projects include the process and start time in the namespace.

Authorization runs before cache access. The example shares the same list among all authorized callers. Include tenant, authorization and query dimensions in the key before caching filtered results. External database writers must invalidate affected keys or allow the TTL to expire. See [cache consistency](storage.md) and run `python -B tools/preset.py --image` from the framework root to exercise the generated service against disposable dependencies.

## Generate an OIDC resource server

Run `rustra new secure-service --auth oidc --openapi`. For an external identity provider, set `RUSTRA_OIDC_ISSUER` to an HTTPS issuer URL and `RUSTRA_OIDC_AUDIENCE` to the API's client identifier before starting the service. Doctor checks these environment keys. The service validates discovery and access tokens at runtime. Every registered operation needs the `rustra.access` scope. Writes additionally need the API client role `writer`, and the OpenAPI endpoint needs `docs`. Scope and role requirements are exported with each operation. Apply tenant-specific storage policies in your application.

The local issuer is available at `http://127.0.0.1:<RUSTRA_LOCAL_OIDC_PORT>/realms/rustra`. The client credentials grant for `local-check` uses `RUSTRA_LOCAL_SECRET`. It grants read access and the docs role. This is a local development realm. Only debug builds with an explicit `RUSTRA_TEST_OIDC_LOOPBACK=1` may use the test issuer on a loopback IP over HTTP. For interactive code login, cookies, CSRF, local logout and tenant checks see [the security example](security.md).

## Add components

Run each command from a generated project root. For a database-backed example, first create a separate project with `rustra new user-service --template enterprise --database postgres --openapi --docker`.

```sh
rustra generate module user
rustra generate controller user
rustra generate service user
rustra generate repository user
rustra generate entity user
rustra generate migration create_users
rustra generate resource product
rustra generate test payment
rustra inspect
rustra dependencies
rustra routes
rustra doctor
rustra architecture check
rustra api export
rustra api check --baseline old.json --current new.json
```

Generators use lowercase snake_case names. A controller defines `GET /user`. A service trims and validates names. A repository includes its entity. A resource adds a repository, list and create handlers, validation, and a migration for PostgreSQL. Collection paths and default table names append a literal `s`. A migration named `create_users` uses the table `users`. SQL files can also be generated for review in a memory project. A named integration test checks the application's success and missing-route behavior. Run `cargo test` from the generated project.

Set `DATABASE_URL` using your process environment. Review SQL before running `cargo run -- --migrate` against your development database. Normal server startup connects without applying migrations. For a local container build, run `docker buildx build --build-context framework=/absolute/path/to/Rustra --load -t user-service .` from the service root. Keep the two manifests synchronized when adding dependencies. Supply runtime credentials separately.

## Preview an existing test schema

Use a restricted reader login in `RUSTRA_TEST_DATABASE_URL` for generation. The CLI reads metadata in a read-only transaction and never prints credentials. Use the same table shape in the application's runtime database.

```sh
rustra generate entity person --from-table people --dry-run
rustra generate resource person --from-table people --dry-run --json
rustra generate resource person --from-table people
```

The importer accepts public base tables with a visible primary key and lowercase Rust-compatible identifiers. It maps smallint, integer, bigint, boolean, text and varchar, wrapping nullable columns in Option. Unsupported types stop generation. The initial resource is read-only and orders up to 100 rows by primary key. No migration is generated. Common credential column names are excluded from serialization by a heuristic. Review all fields and restrict access before exposing this endpoint.

## Inspect and automate

The project manifest is `rustra.json`. The module graph uses `src/modules/<name>/module.json` with `name`, `requires`, `provides` and `layer`. Domain modules may depend only on domain modules. Features may depend on domain or feature modules. Adapters may use all three layers. A missing dependency, duplicate provider, cycle, invalid registration or duplicate method and path is an error. Endpoint descriptors live next to their controller or resource, with the operation ID naming the Rust handler. Build output goes into Cargo's OUT_DIR.

`dependencies` and `inspect` show direct Cargo edges from `cargo metadata --no-deps` and the declared module graph. Architecture checks concern registered boundaries. The unused-dependency scan searches Rust tokens and can miss macro or conditional usage. Its warnings are advisory. Doctor also resolves application configuration and checks required environment keys without printing values. Routes lists runtime endpoints, including the optional OpenAPI path.

Use `--json` for one compact JSON document. Help is available on commands and subcommands. Exit 0 means success, including advisory warnings. Exit 1 indicates failing diagnostics or a breaking contract. Exit 2 covers invalid arguments, I/O errors, file conflicts, malformed input or a contract requiring review. Use `--dry-run` or `--preview` on new, generate and api export to inspect planned files. The private .env entry omits its contents and has `private: true`. The `new` JSON result includes `development.services` and `development.auto_start`. Replays preserve local edits to .env and accept identical generated files. A conflict stops the plan before any writes. Keep manual edits and choose a different name or directory to resolve collisions.

Bare `api export` writes the registered contract, Postman collection and three clients to `api/`. To export another contract use `rustra api export --input SPEC.json --out DIRECTORY`. See [the API profile](contracts.md) for client restrictions. Use a fresh output directory for changed contracts.

Run `cargo test --locked -p rustra-cli` for CLI regressions. Run `python -B tools/cli.py` from the framework workspace with Docker and Cargo for full generation, database and HTTP tests. Add `--image` to build a generated service with a local BuildKit context and exercise its OpenAPI and resource endpoints in a disposable container.
