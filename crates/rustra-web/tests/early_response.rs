use rustra_web::{App, http::StatusCode, routing::post};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::{Duration, timeout},
};

#[tokio::test]
async fn early_rejection_survives_a_split_post_body() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = App::new().route("/private", post(|| async { StatusCode::UNAUTHORIZED }));
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(app.serve_on(listener, async { stopped.await.unwrap() }));
    timeout(Duration::from_secs(10), async {
        for _ in 0..24 {
            let mut socket = TcpStream::connect(address).await.unwrap();
            socket.set_nodelay(true).unwrap();
            socket.write_all(b"POST /private HTTP/1.1\r\nHost: localhost\r\nContent-Length: 4\r\nConnection: close\r\n\r\n").await.unwrap();
            // The server can finish the denial before the body reaches the socket.
            tokio::task::yield_now().await;
            socket.write_all(b"data").await.unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).await.unwrap();
            assert!(reply.starts_with("HTTP/1.1 401 "));
        }
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
