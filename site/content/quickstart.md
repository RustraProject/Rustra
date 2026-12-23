# Quickstart

Run the included HTTP service and change its response. You need Git, Rust 1.88 or later, and Cargo. The example runs locally without a database, Docker or credentials.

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

For a standalone application, follow the [CLI guide](../../docs/cli.md) to generate a project or read [Core concepts](concepts.md) to wire the dependencies yourself.
