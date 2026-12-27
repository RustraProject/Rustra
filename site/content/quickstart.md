# Quickstart

Run the included HTTP service and change its response. You need Git, Rust 1.94.1 or later, and Cargo. The example runs locally without a database, Docker or credentials.

## Get the source

Rustra is a development preview. Work from a checkout while the workspace crates are unpublished. If you already have the repository, open its root and skip the clone.

```sh
git clone https://github.com/RustraProject/Rustra.git
cd Rustra
```

## Run the service

Start the [hello example](../../examples/hello/src/main.rs) on the loopback interface. Keep this terminal open while testing.

```sh
cargo run --locked -p hello -- 127.0.0.1:8080
```

Wait for `Listening on 127.0.0.1:8080`. If the port is busy, replace `8080` with `0` and use the port printed on startup.

## Make a request

Open a second terminal or visit the same address in a browser. In Windows PowerShell, use `curl.exe` if `curl` is an alias.

```sh
curl -i http://127.0.0.1:8080/hello
```

Expect HTTP `200`, a `text/plain; charset=utf-8` content type and this body.

```text
Hello, Rustra!
```

Check the other route with `curl http://127.0.0.1:8080/health/live`. It returns `ok`.

## Change the handler

Open [examples/hello/src/lib.rs](../../examples/hello/src/lib.rs). The handler is an async closure. Each call to `route` adds a method and a path to the same application.

<!-- hello-source -->

Change the greeting, stop the server with Ctrl+C, and run the same Cargo command again. Confirm the new text with the first request. Restore the original greeting before running the example tests.

```sh
cargo test --locked -p hello
```

## Start your own project

Stop the example to free port 8080. From the framework checkout, generate a standalone service in a sibling directory.

```sh
cargo build --locked -p rustra-cli
./target/debug/rustra new ../shop-api --openapi
cd ../shop-api
cargo run
```

In PowerShell use `./target/debug/rustra.exe` for the second command. Visit `/hello` and `/openapi.json` on the printed address. The generated service reads its own private `.env` in debug builds. This example runs without Docker.

To add PostgreSQL, Redis or a local OIDC provider during creation, follow the [CLI and Docker Compose guide](../../docs/cli.md). You can also [create the project in RustRover](../../docs/cli.md#create-a-project-in-rustrover) or read [Core concepts](concepts.md) to wire dependencies yourself.
