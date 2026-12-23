#[tokio::main]
async fn main() -> std::io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Listening on {}", listener.local_addr()?);
    hello::app()
        .serve_on(listener, async {
            if let Err(err) = tokio::signal::ctrl_c().await {
                eprintln!("Failed to register shutdown signal: {err}");
            }
        })
        .await
}
