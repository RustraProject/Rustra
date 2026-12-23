# Configuration and lifecycle

Load layered settings, start plugins in dependency order and drain HTTP connections on shutdown.

## Load settings

```toml
# application.toml
[server]
host = "127.0.0.1"
port = 8080
shutdown_ms = 30000

[database]
url = "${DATABASE_URL}"
```

`Config::from_dir(path, Profile::Dev)` reads optional application.toml and application-dev.toml in order. Other profiles are Test and Prod. Files merge recursively by table. Explicit `.env(entries)` overlays settings using `RUSTRA__SERVER__PORT`. Unprefixed names supply interpolation values. CLI arguments such as `--server.port=9000` win regardless of source registration order. Scalars supplied directly by environment and CLI are parsed as integers, booleans or text. Substitution in TOML strings is single-pass and yields text. Missing placeholders fail resolution. Pass only the environment entries needed by the application.

## Start the host

```rust
use rustra::{config::{Config, Profile}, web::{App, Host}};

async fn run(app: App) -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_dir(".", Profile::Dev)?
        .env(std::env::vars())
        .args(std::env::args().skip(1))?
        .resolve()?;
    println!("{}", settings.redacted());
    Host::new(app, settings).run(std::future::pending()).await?;
    Ok(())
}
```

The example illustrates an externally supervised host. Supply a shutdown future for graceful exit. The hello executable accepts a positional address instead. Port is 1–65535 and shutdown_ms is 1–86400000. Use a pre-bound listener with port zero for ephemeral ports. Only the server address and timeout appear in Settings diagnostics. Deserialize custom sections with `Settings::section::<T>("database")`. Validation never contacts a database.

## Plugin lifecycle

`Host::plugin` registers a plugin. Its name and advertised capabilities must be unique. Dependency order is validated before startup. The first ready plugin in registration order starts next. On failure the partially initialized plugin is stopped before successful predecessors in reverse order. Stop must handle partial initialization and complete promptly. Observe Starting, Ready, Stopping and Stopped via `Host::observe`. A failed startup skips Ready. A cloned context exposes readiness.

## Graceful shutdown

The HTTP/1 server accepts up to 1024 concurrent sockets and limits header reads to 15 seconds. Shutdown closes the listener, signals graceful connection shutdown and waits up to the configured HTTP drain deadline. Remaining tasks are aborted and joined, then plugins stop in reverse order. A timeout returns TimedOut. Plugin callbacks are cooperative and run outside the HTTP deadline.
