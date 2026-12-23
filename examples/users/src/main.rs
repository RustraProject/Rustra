#[rustra::main]
async fn main() -> std::io::Result<()> {
    let assets = std::env::args()
        .any(|a| a == "--docs")
        .then_some(std::path::Path::new(
            "tools/clients/node_modules/swagger-ui-dist",
        ));
    let app = users::with_docs(assets)?;
    let port = if std::env::args().any(|a| a == "--ephemeral") {
        0
    } else {
        8080
    };
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    app.serve_on(listener, async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            eprintln!("Signal registration failed: {e}");
        }
    })
    .await
}
