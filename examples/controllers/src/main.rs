#[kit::main]
async fn main() -> std::io::Result<()> {
    use kit::{
        config::{Config, Profile},
        web::{Host, tokio},
    };
    let settings = Config::from_dir(".", Profile::Dev)
        .and_then(|c| c.env(std::env::vars()).args(std::env::args().skip(1)))
        .and_then(Config::resolve)
        .map_err(std::io::Error::other)?;
    let app = controllers::app().map_err(std::io::Error::other)?;
    Host::new(app, settings)
        .plugin(controllers::heartbeat::Heartbeat::default())
        .run(async {
            if let Err(e) = tokio::signal::ctrl_c().await {
                eprintln!("Signal registration failed: {e}");
            }
        })
        .await
}
