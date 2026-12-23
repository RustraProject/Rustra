//! Loopback integration sample. Start with python -B tools/operations.py.
use rustra::{
    config::Config,
    observability::{
        Telemetry,
        actuator::{self, Shutdown},
        health::Health,
        logging,
        otlp::Export,
        tracing::Operation,
    },
    postgres::{Database, PoolPolicy, sqlx},
    security::oauth2::Authority,
    web::{App, Host, http::StatusCode, routing::get},
};
use std::{env, time::Duration};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing::subscriber::set_global_default(logging::json(std::io::stderr))?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let settings = Config::new()
        .env([(
            "RUSTRA__PRIVATE__MARKER",
            env::var("RUSTRA_TEST_MARKER").unwrap_or_default(),
        )])
        .args([
            format!("--server.port={}", address.port()),
            "--server.shutdown_ms=3000".into(),
        ])?
        .resolve()?;
    let authority =
        Authority::for_loopback_test(&env::var("RUSTRA_TEST_ISSUER")?, "rustra-api").await?;
    let mut export = Export::new(env::var("RUSTRA_TEST_OTLP")?);
    export.capacity = 16;
    export.flush_timeout = Duration::from_secs(2);
    export.request_timeout = Duration::from_secs(1);
    let obs = Telemetry::new(&env::var("RUSTRA_TEST_SERVICE")?, Some(export))?;
    let mut app = App::new().route("/ping", get(|| async { "pong" }));
    let database = if let Ok(url) = env::var("RUSTRA_TEST_DATABASE_URL") {
        let db = Database::connect(
            &url,
            PoolPolicy {
                connections: 4,
                acquire: Duration::from_millis(450),
                statement: Duration::from_secs(1),
            },
        )
        .await?;
        let pool = db.pool().clone();
        let telemetry = obs.clone();
        app = app.route(
            "/people/{user}",
            get(move || async move {
                let query = sqlx::query_scalar::<_, i32>("SELECT $1::integer")
                    .bind(1)
                    .fetch_one(&pool);
                match telemetry.sql(Operation::Select, query).await {
                    Ok(1) => StatusCode::OK,
                    _ => StatusCode::SERVICE_UNAVAILABLE,
                }
            }),
        );
        Some(db)
    } else {
        None
    };
    if let Ok(url) = env::var("RUSTRA_TEST_BACKEND") {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()?;
        let telemetry = obs.clone();
        app = app.route(
            "/orders/{order}",
            get(move || async move {
                match telemetry
                    .send(client.get(format!("{url}/people/10001")))
                    .await
                {
                    Ok(response) => response.status(),
                    Err(_) => StatusCode::BAD_GATEWAY,
                }
            }),
        );
    }
    let shutdown = Shutdown::default();
    let host = Host::new(app, settings)
        .plugin(obs.clone())
        .try_map_router(|router, context, settings| {
            let mut health = Health::new(context).within(Duration::from_millis(750));
            if let Some(db) = database {
                health = health.postgres(db, obs.clone());
            }
            let management = actuator::router(
                &obs,
                health.clone(),
                settings,
                authority,
                Some(shutdown.clone()),
            )?;
            let routes = rustra::error::protect(router, 4096)
                .merge(health.routes())
                .merge(management);
            Ok::<_, rustra::security::Error>(obs.instrument(routes))
        })?;
    println!("Listening on {address}");
    host.run_on(listener, async {
        tokio::select! {
            _=shutdown.wait()=>{}
            _=tokio::signal::ctrl_c()=>{}
        }
    })
    .await?;
    Ok(())
}
