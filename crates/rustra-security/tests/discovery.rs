use rustra_security::{Error, oauth2::Authority};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

#[tokio::test]
async fn reject_mismatched_metadata_before_fetching_keys() {
    for wrong_issuer in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let issuer = format!("{base}/realm");
        let body = serde_json::json!({
            "issuer":if wrong_issuer {format!("{base}/other")}else{issuer.clone()},
            "authorization_endpoint":format!("{base}/authorize"),
            "token_endpoint":format!("{base}/token"),
            "jwks_uri":"https://unrelated.example/keys",
        })
        .to_string();
        let handle = tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut data = [0; 4096];
            let n = client.read(&mut data).await.unwrap();
            assert!(data[..n].starts_with(b"GET /realm/.well-known/openid-configuration "));
            let message = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{body}",
                body.len()
            );
            client.write_all(message.as_bytes()).await.unwrap();
        });
        assert!(matches!(
            Authority::for_loopback_test(&issuer, "api").await,
            Err(Error::Config)
        ));
        handle.await.unwrap();
    }
}
