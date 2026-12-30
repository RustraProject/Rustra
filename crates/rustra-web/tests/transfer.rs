use axum::{body::Body, extract::ConnectInfo, routing::get};
use rustra_web::{App, routing::post};
use std::net::SocketAddr;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::{Duration, timeout},
};

async fn headers(client: &mut BufReader<TcpStream>) -> String {
    let mut text = String::new();
    while !text.ends_with("\r\n\r\n") {
        assert!(client.read_line(&mut text).await.unwrap() > 0);
        assert!(text.len() < 4096);
    }
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
    text.to_ascii_lowercase()
}

async fn chunks(client: &mut BufReader<TcpStream>, mut expected: &[u8]) {
    // HTTP chunk boundaries can differ from both TCP packets and input chunks.
    loop {
        let mut size = String::new();
        client.read_line(&mut size).await.unwrap();
        let size = usize::from_str_radix(size.trim(), 16).unwrap();
        assert_eq!(size == 0, expected.is_empty());
        assert!(size <= expected.len());
        let mut data = vec![0; size + 2];
        client.read_exact(&mut data).await.unwrap();
        assert_eq!(&data[..size], &expected[..size]);
        assert_eq!(&data[size..], b"\r\n");
        expected = &expected[size..];
        if expected.is_empty() {
            return;
        }
    }
}

async fn pipeline(addr: SocketAddr) {
    let socket = TcpStream::connect(addr).await.unwrap();
    let peer = socket.local_addr().unwrap().to_string();
    let mut client = BufReader::new(socket);
    // Queue the next route before reading the previous response.
    let requests =
        b"GET /peer HTTP/1.1\r\nHost: localhost\r\n\r\nGET /ok HTTP/1.1\r\nHost: localhost\r\n\r\n";
    client.write_all(&requests.repeat(8)).await.unwrap();
    for _ in 0..8 {
        for expected in [peer.as_str(), "ok"] {
            assert!(
                headers(&mut client)
                    .await
                    .contains(&format!("content-length: {}\r\n", expected.len()))
            );
            let mut body = vec![0; expected.len()];
            client.read_exact(&mut body).await.unwrap();
            assert_eq!(body, expected.as_bytes());
        }
    }
}

#[tokio::test]
async fn pipelined_routes_preserve_order_and_connection_identity() {
    timeout(Duration::from_secs(10), async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = App::new()
            .route(
                "/peer",
                get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move {
                    tokio::task::yield_now().await;
                    peer.to_string()
                }),
            )
            .route("/ok", get(|| async { "ok" }));
        let (stop, closed) = oneshot::channel();
        let task = tokio::spawn(app.serve_on(listener, async { closed.await.unwrap() }));
        tokio::join!(
            pipeline(addr),
            pipeline(addr),
            pipeline(addr),
            pipeline(addr)
        );
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

async fn exchange() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let payload = (0..1024 * 1024)
        .map(|i| (i % 251) as u8)
        .collect::<Vec<_>>();
    let data = payload.clone();
    let app = App::new()
        .route(
            "/peer",
            get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.to_string() }),
        )
        .route("/large", get(move || async move { data }))
        .route(
            "/echo",
            post(|body: Body| async move { Body::from_stream(body.into_data_stream()) }),
        );
    let (stop, closed) = oneshot::channel();
    let task = tokio::spawn(app.serve_on(listener, async { closed.await.unwrap() }));
    let socket = TcpStream::connect(addr).await.unwrap();
    let peer = socket.local_addr().unwrap().to_string();
    let mut client = BufReader::new(socket);
    client
        .write_all(b"GET /peer HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    assert!(
        headers(&mut client)
            .await
            .contains(&format!("content-length: {}\r\n", peer.len()))
    );
    let mut identity = vec![0; peer.len()];
    client.read_exact(&mut identity).await.unwrap();
    assert_eq!(identity, peer.as_bytes());

    client
        .write_all(b"GET /large HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    assert!(
        headers(&mut client)
            .await
            .contains("content-length: 1048576\r\n")
    );
    let mut body = vec![0; payload.len()];
    client.read_exact(&mut body).await.unwrap();
    assert_eq!(body, payload);

    // A server buffering the entire body would deadlock at the first response chunk.
    client.write_all(b"POST /echo HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n").await.unwrap();
    assert!(
        headers(&mut client)
            .await
            .contains("transfer-encoding: chunked\r\n")
    );
    chunks(&mut client, b"first").await;
    client.write_all(b"4\r\nlast\r\n0\r\n\r\n").await.unwrap();
    chunks(&mut client, b"last").await;
    chunks(&mut client, b"").await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn keep_alive_preserves_peer_large_body_and_backpressured_stream() {
    timeout(Duration::from_secs(10), exchange())
        .await
        .expect("HTTP response or shutdown timed out");
}
