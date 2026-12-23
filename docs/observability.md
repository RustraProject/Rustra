# Operating a Rustra service

Enable `observability` on the local `rustra` dependency. The [standalone consumer](../fixtures/observability/src/main.rs) compiles without a database or authentication provider. Add `postgres` for `Health::postgres` and `security` for the protected actuator. The [two-service example](../examples/operations/src/main.rs) also enables `validation` for the P05 error boundary.

## Start with the executable example

From the repository root with Docker, Python 3 and Cargo available, run the following commands.

```sh
cargo test --locked -p rustra-observability
python -B tools/operations.py
python -B tools/dashboard.py
python -B tools/loki.py
```

The first Python script provisions a temporary identity realm, an OTLP Collector, PostgreSQL and separate frontend and backend processes. Only its disposable database is paused. It checks recovery, credentials, trace ancestry, scrape output, bounded export failure and final flush. The second script checks the dashboard queries and imports the dashboard into a temporary Grafana instance. The third script runs the Alloy block below with a synthetic JSON line and verifies the documented query against Loki. All published test ports use loopback. Never point the example at production resources.

## Attach to a host

Create one telemetry instance per service. Use a short static name. Install the JSON subscriber once in the binary if the application has no tracing subscriber. Applications that already use tracing can record the `rustra::operations` and `rustra_error` targets through their own subscriber. Use a bounded logging writer when the destination may block.

```rust
use rustra::{
    config::Config,
    observability::{Telemetry, health::Health, logging, otlp::Export},
    web::{App, Host, routing::get},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing::subscriber::set_global_default(logging::json(std::io::stderr))?;
    let export = Export::new("http://127.0.0.1:4318/v1/traces");
    let obs = Telemetry::new("catalog", Some(export))?;
    let app = App::new().route("/", get(|| async { "ok" }));
    let host = Host::new(app, Config::new().resolve()?)
        .plugin(obs.clone())
        .try_map_router(|router, context, _| {
            let router = router.merge(Health::new(context).routes());
            Ok::<_, std::io::Error>(obs.instrument(router))
        })?;
    host.run(async { let _ = tokio::signal::ctrl_c().await; }).await?;
    Ok(())
}
```

The binary needs Tokio with macros, signal and a runtime, plus tracing 0.1. Pass `None` instead of an export configuration for local metrics and request correlation alone. Register the telemetry plugin first so reverse-order cleanup flushes after request tasks and later plugins stop. When using an external server, drain its requests first and then await `obs.shutdown()`. The HTTP grace period and export deadline are separate budgets. A false result records an export failure or incomplete shutdown. Check the drop counter separately for queue overflow.

## Health and management

| Operation | Meaning |
| --- | --- |
| GET /health/startup | Returns 200 while the host is in the ready phase, independent of external dependencies. |
| GET /health/live | Returns 200 until the lifecycle reaches stopped. No database or Collector access. |
| GET /health/ready | Requires ready phase and successful required checks within one shared deadline. Failure returns 503. |
| GET /manage/status | Returns the lifecycle phase and current dependency-aware readiness. |
| GET /manage/settings | Only the service name, effective server port and HTTP shutdown timeout are exposed. |
| GET /manage/metrics | Prometheus text format 0.0.4. |
| POST /manage/shutdown | Optional. Returns 202 and signals the host to stop. |

The host starts accepting traffic after plugin startup and closes its listener on shutdown. Probes expose only status codes. `Health::require` accepts an asynchronous check returning a boolean. Checks run sequentially inside a one-second default budget. Use `within` to change it. `health.postgres(database, obs.clone())` adds a live SELECT through the P06 connection pool. Set acquisition and statement timeouts on the pool too. The sample uses a 750 ms readiness deadline and verifies recovery within ten seconds of unpausing its database.

Management routes require explicit mounting with `actuator::router` and a P10 authority. The API audience needs the `operator` client role and the `rustra.manage` scope. Anonymous requests return 401 and insufficient grants return 403. Leave the last argument as `None` to disable remote shutdown. To opt in, pass a cloned `Shutdown` to the actuator and include its `wait()` future in the host stop condition. Shutdown additionally requires a `shutdown` client role and a unique Idempotency-Key. Keep management access on a restricted network and use HTTPS. The [sample](../examples/operations/src/main.rs) shows the required wiring. Its synthetic business routes are public. Apply a separate [security guard](security.md) to private business routes before merging probes.

## Trace and log correlation

Wrap the final router with `obs.instrument` so status and timing include authorization and normalized errors. The request extension `Correlation` and `observability::tracing::current()` expose the W3C trace ID and local server span ID. Responses carry `x-trace-id` and `x-request-id`. A client-supplied request ID is ignored. The P05 JSON error uses the same trace ID. Each service generates a new request ID. Trace context is correlation data and grants no authorization.

The middleware uses [W3C Trace Context](https://www.w3.org/TR/trace-context/) through the [SDK propagator](https://docs.rs/opentelemetry_sdk/latest/opentelemetry_sdk/propagation/struct.TraceContextPropagator.html). Invalid or duplicate traceparent headers start a fresh trace. Context is attached while polling futures through [FutureExt](https://docs.rs/opentelemetry/latest/opentelemetry/context/trait.FutureExt.html). Detached tasks need explicit context capture. Use `obs.send(client.get(url))` to create a client span and inject context into a trusted outgoing request. For another HTTP transport use `observability::tracing::inject` on its header map. Avoid propagating external state across trust boundaries.

Wrap an actual SQL future with `obs.sql(Operation::Select, query.fetch_one(db.pool())).await`. Explicit instrumentation also covers direct SQLx operations, including transactions when wrapped by the caller. Unwrapped queries produce no automatic span. Only a fixed operation name and database system are attached. Statements, parameters, bind values, raw URLs, headers and request bodies are absent from framework access logs. Timing ends when response headers become available. Streaming body time is outside this measurement.

## Collector and export limits

Use [the Collector configuration](../ops/collector.yaml) with the contrib image. This shell example uses a fresh writable folder and the host user's non-root UID. The Python harness implements the equivalent on Windows.

```sh
TRACE_DIR="$(mktemp -d)"
docker run --rm -p 127.0.0.1:4318:4318 --user "$(id -u):$(id -g)" \
  --mount "type=bind,source=$PWD/ops/collector.yaml,target=/etc/rustra.yaml,readonly" \
  --mount "type=bind,source=$TRACE_DIR,target=/tmp" \
  otel/opentelemetry-collector-contrib:0.147.0 --config=/etc/rustra.yaml
```

The local receiver writes OTLP JSON lines to `rustra-traces.json` in the mounted directory. Use an authenticated backend for persistent storage. The Rust exporter sends [OTLP/HTTP protobuf](https://opentelemetry.io/docs/specs/otlp/) traces to the full endpoint URL. Use HTTPS beyond local testing and control the SDK's OTEL environment, including any exporter headers. A bounded nonblocking queue holds 256 spans by default, plus at most 64 in a batch. Failed sends drop the batch and impose a one-second cooldown. No retries accumulate. The default request timeout is two seconds and the final drain budget is three seconds. Saturation, timeout and cancellation are observable through `rustra_otlp_spans_dropped_total`. See [Collector installation](https://opentelemetry.io/docs/collector/install/docker/).

## Prometheus and Grafana

Give the scraper only the monitoring scope and operator role. Configure a [Prometheus scrape job](https://prometheus.io/docs/prometheus/latest/configuration/configuration/) and rotate the access token file before expiration. Replace the host with the private TLS endpoint.

```yaml
scrape_configs:
  - job_name: rustra
    scheme: https
    metrics_path: /manage/metrics
    authorization:
      type: Bearer
      credentials_file: /run/secrets/rustra-monitor-token
    static_configs:
      - targets: ["catalog.example.invalid:443"]
```

The [Prometheus encoder](https://docs.rs/prometheus/0.14.0/prometheus/struct.TextEncoder.html) uses a private registry per service. HTTP series use a fixed method vocabulary and registered route templates. Missing routes collapse to `unmatched`. Status uses a class such as `5xx`. Resource identifiers and URL queries never become labels. Keep static service names stable across replicas. See [label guidance](https://prometheus.io/docs/practices/naming/).

[Import](https://grafana.com/docs/grafana/latest/visualizations/dashboards/build-dashboards/import-dashboards/) [ops/grafana.json](../ops/grafana.json), select a Prometheus source and choose one or more services. The panels show request rate, server error percentage, HTTP and SQL p95 latency, route traffic, pending spans, drops and failed batches. A panel with no observations can display no data. Check `up{job="rustra"}` separately to distinguish scrape failure.

## Connect JSON logs to Loki

Capture the [tracing JSON writer](https://docs.rs/tracing-subscriber/latest/tracing_subscriber/fmt/index.html) in a dedicated rotating file such as `/var/log/rustra/access.jsonl`. Grant Grafana Alloy read access to that file and configure a local Loki receiver. Use TLS and secret-managed authentication for remote Loki.

```alloy
loki.source.file "rustra" {
  targets = [{ __path__ = "/var/log/rustra/access.jsonl", job = "rustra" }]
  forward_to = [loki.process.rustra.receiver]
}

loki.process "rustra" {
  stage.json {
    expressions = { service = "fields.service", event = "fields.event" }
  }
  stage.labels {
    values = { service = "", event = "" }
  }
  forward_to = [loki.write.local.receiver]
}

loki.write "local" {
  endpoint {
    url = "http://127.0.0.1:3100/loki/api/v1/push"
  }
}
```

After issuing a request, search Grafana Explore with `{job="rustra", event="http"} | json | fields_trace_id="<trace-id>"`. Leave trace and request identifiers in the JSON record to avoid a new Loki stream for every request. See [Alloy file source](https://grafana.com/docs/alloy/latest/reference/components/loki/loki.source.file/), [processing stages](https://grafana.com/docs/alloy/latest/reference/components/loki/loki.process/) and [Loki ingestion](https://grafana.com/docs/loki/latest/send-data/alloy/).
