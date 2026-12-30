//! One public, read-only catalog route and optional loopback demonstration.
use axum::{Router, http::Method, routing::get};
use rustra::{
    discovery::Discovery,
    gateway::{Access, CancellationToken, Config, Gateway, Replay, Route},
    http_client::Limits,
    observability::Telemetry,
    resilience::Budget,
};
use std::{env, error::Error, time::Duration};
use tokio::{net::TcpListener, task::JoinSet};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:8090").await?;
    run(
        listener,
        env::args().nth(1).as_deref() == Some("--demo"),
        async {
            let _ = tokio::signal::ctrl_c().await;
        },
    )
    .await
}

async fn run(
    listener: TcpListener,
    demo_mode: bool,
    until: impl Future<Output = ()>,
) -> Result<(), Box<dyn Error>> {
    let mut demo = JoinSet::new();
    let discovery = if demo_mode {
        let mut origins = Vec::new();
        for name in ["catalog-a", "catalog-b"] {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            origins.push(format!(
                "http://localhost:{}",
                listener.local_addr()?.port()
            ));
            let app = Router::new()
                .route("/ready", get(|| async { "ready" }))
                .route("/items", get(move || async move { name }));
            demo.spawn(async move { axum::serve(listener, app).await });
        }
        Discovery::hosts(&[&origins[0], &origins[1]])?
    } else if let Some(path) = env::var_os("RUSTRA_GATEWAY_REGISTRY") {
        Discovery::registry(path)?
    } else {
        let origins = env::var("RUSTRA_UPSTREAMS")?;
        Discovery::hosts(&origins.split(',').map(str::trim).collect::<Vec<_>>())?
    };
    let config = Config {
        discovery,
        health_path: "/ready".into(),
        routes: vec![Route {
            method: Method::GET,
            path: "/v1/catalog".into(),
            upstream_path: "/items".into(),
            access: Access::Public,
            replay: Replay::SafeOnly,
        }],
        limits: Limits::new(1024, 1024 * 1024)?,
        budget: Budget::new(
            Duration::from_secs(3),
            Duration::from_secs(1),
            2,
            Duration::from_millis(50),
        )?,
        active: 32,
        waiting: 16,
        failure_threshold: 3,
        cooldown: Duration::from_secs(10),
    };
    let telemetry = Telemetry::new("catalog-edge", None)?;
    let gateway = Gateway::new(config, telemetry.clone()).await?;
    let stop = CancellationToken::new();
    let monitor = gateway.clone();
    let shutdown = stop.clone();
    let task =
        tokio::spawn(async move { monitor.maintain(Duration::from_secs(5), shutdown).await });
    let router = gateway.router().route(
        "/ready",
        get(move || {
            let gateway = gateway.clone();
            async move {
                if gateway.ready() {
                    axum::http::StatusCode::OK
                } else {
                    axum::http::StatusCode::SERVICE_UNAVAILABLE
                }
            }
        }),
    );
    println!("Listening at http://{}/v1/catalog", listener.local_addr()?);
    let result = rustra::web::App::new()
        .merge(telemetry.instrument(router))
        .serve_on(listener, until)
        .await;
    stop.cancel();
    task.await??;
    telemetry.shutdown().await;
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn demo_ready_alternates_and_shuts_down() -> Result<(), Box<dyn Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let stop = CancellationToken::new();
        let server = run(listener, true, stop.clone().cancelled_owned());
        let client = async {
            let client = reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(8))
                .build()?;
            assert_eq!(
                client
                    .get(format!("http://{addr}/ready"))
                    .send()
                    .await?
                    .status(),
                200
            );
            for expected in ["catalog-a", "catalog-b"].into_iter().cycle().take(6) {
                let result = client
                    .get(format!("http://{addr}/v1/catalog"))
                    .send()
                    .await?
                    .text()
                    .await?;
                assert_eq!(result, expected);
            }
            stop.cancel();
            Ok::<_, Box<dyn Error>>(())
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::try_join!(server, client)
        })
        .await??;
        Ok(())
    }
}
