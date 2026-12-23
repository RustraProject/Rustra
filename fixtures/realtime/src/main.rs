use framework::{
    observability::Telemetry,
    realtime::{Gateway, Rooms},
    security::oauth2::Authority,
};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let identity = Authority::discover(&std::env::var("RUSTRA_ISSUER")?, "rustra-api").await?;
    let telemetry = Telemetry::new("rooms", None)?;
    let app = Gateway::new(Rooms::new(["a", "b"])?, identity, telemetry.clone());
    let listener = TcpListener::bind("127.0.0.1:8080").await?;
    let result = app
        .serve(listener, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await;
    if !telemetry.shutdown().await {
        return Err("export failed".into());
    }
    result?;
    Ok(())
}
