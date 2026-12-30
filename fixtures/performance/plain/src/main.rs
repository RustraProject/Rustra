#[path = "../../control.rs"]
mod control;

#[tokio::main(worker_threads = 2)]
async fn main() -> std::io::Result<()> {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let stop = control::shutdown();
    println!("Listening on {}", socket.local_addr()?);
    #[cfg(feature = "framework")]
    return hello::app().serve_on(socket, stop).await;
    #[cfg(not(feature = "framework"))]
    axum::serve(socket, axum_baseline::router())
        .with_graceful_shutdown(stop)
        .await
}
