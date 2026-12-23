mod common;
use common::*;
use framework::grpc::{PublishRequest, WatchRequest, rooms_client::RoomsClient};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    time::{Duration, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{self, Message, client::IntoClientRequest},
};
use tonic::{Code, Request, transport::Channel};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
async fn open(app: &Server, room: &str, user: &str) -> Result<Socket, tungstenite::Error> {
    let mut req = format!("{}/rooms/{room}/ws", app.base.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", token(user)).parse().unwrap(),
    );
    req.headers_mut()
        .insert("traceparent", PARENT.parse().unwrap());
    let (ws, resp) = connect_async(req).await?;
    assert_eq!(resp.headers()["x-trace-id"], TRACE);
    Ok(ws)
}
async fn receive(ws: &mut Socket) -> Message {
    timeout(Duration::from_secs(8), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}
async fn message(ws: &mut Socket) -> Value {
    loop {
        match receive(ws).await {
            Message::Text(value) => return serde_json::from_str(&value).unwrap(),
            Message::Ping(_) => ws.flush().await.unwrap(),
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}
async fn send(ws: &mut Socket, data: Value) {
    ws.send(Message::Text(data.to_string().into()))
        .await
        .unwrap();
}
async fn closed(ws: &mut Socket, code: u16, reason: &str) {
    loop {
        match receive(ws).await {
            Message::Close(Some(frame)) => {
                assert_eq!(u16::from(frame.code), code);
                assert_eq!(frame.reason.as_str(), reason);
                return;
            }
            Message::Ping(_) => continue,
            other => panic!("expected a close frame, got {other:?}"),
        }
    }
}
async fn graph(app: &Server, room: &str, user: &str, query: &str) -> Value {
    let res = app
        .http
        .post(format!("{}/rooms/{room}/graphql", app.base))
        .bearer_auth(token(user))
        .header("traceparent", PARENT)
        .json(&json!({"query":query}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["x-trace-id"], TRACE);
    res.json().await.unwrap()
}
fn rpc<T>(user: &str, input: T) -> Request<T> {
    let mut req = Request::new(input);
    req.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", token(user)).parse().unwrap(),
    );
    req.metadata_mut()
        .insert("traceparent", PARENT.parse().unwrap());
    req
}
fn watch(user: &str) -> Request<WatchRequest> {
    rpc(
        user,
        WatchRequest {
            room: "a".into(),
            after: None,
        },
    )
}
async fn client(app: &Server) -> RoomsClient<Channel> {
    RoomsClient::connect(app.base.clone()).await.unwrap()
}

#[tokio::test]
async fn shared_authorization_and_protocol_errors() {
    let app = Server::start().await;
    for (user, expected) in [
        ("reader", 403),
        ("wrong-audience", 401),
        ("bob", 403),
        ("no-scope", 403),
    ] {
        let res = app.post("a", user, "forbidden").send().await.unwrap();
        assert_eq!(res.status(), expected);
        assert_eq!(res.json::<Value>().await.unwrap()["trace_id"], TRACE);
    }
    let anon = app
        .http
        .get(format!("{}/rooms/a/messages", app.base))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    assert_eq!(anon.headers()["www-authenticate"], "Bearer");
    let mut grpc = client(&app).await;
    assert_eq!(
        grpc.watch(watch("bob")).await.unwrap_err().code(),
        Code::PermissionDenied
    );
    let status = grpc.watch(watch("wrong-audience")).await.unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
    assert_eq!(status.metadata().get("x-trace-id").unwrap(), TRACE);
    assert_eq!(
        grpc.publish(rpc(
            "reader",
            PublishRequest {
                room: "a".into(),
                text: "x".into()
            }
        ))
        .await
        .unwrap_err()
        .code(),
        Code::PermissionDenied
    );
    for (room, user, query) in [
        ("b", "alice", "{messages{id}}"),
        ("a", "reader", "mutation {publish(text:\"blocked\"){id}}"),
    ] {
        let result = graph(&app, room, user, query).await;
        assert!(result["data"].is_null());
        assert_eq!(result["errors"][0]["extensions"]["code"], "forbidden");
    }
    for user in ["bob", "no-scope"] {
        match open(&app, "a", user).await {
            Err(tungstenite::Error::Http(res)) => assert_eq!(res.status(), 403),
            _ => panic!("unauthorized socket upgrade"),
        }
    }
    let mut reader = open(&app, "a", "reader").await.unwrap();
    send(&mut reader, json!({"text":"blocked"})).await;
    closed(&mut reader, 1008, "forbidden").await;
    let mut writer = open(&app, "a", "alice").await.unwrap();
    send(
        &mut writer,
        json!({"text":"spoof","room":"b","author":"bob"}),
    )
    .await;
    closed(&mut writer, 1007, "invalid_input").await;
    app.active(0).await;
    assert_eq!(
        graph(&app, "a", "reader", "{messages{id}}").await["data"]["messages"],
        json!([])
    );
    app.finish().await;
}

#[tokio::test]
async fn concurrent_writers_share_order_and_trace() {
    let app = Server::start().await;
    let mut grpc = client(&app).await;
    let stream = grpc.watch(watch("reader")).await.unwrap();
    assert_eq!(stream.metadata().get("x-trace-id").unwrap(), TRACE);
    let mut stream = stream.into_inner();
    let mut ws = open(&app, "a", "alice").await.unwrap();
    let mut other = open(&app, "b", "bob").await.unwrap();
    let publish = rpc(
        "alice",
        PublishRequest {
            room: "a".into(),
            text: "grpc".into(),
        },
    );
    let (one, two, three, ()) = tokio::join!(
        app.send("http"),
        grpc.publish(publish),
        graph(
            &app,
            "a",
            "alice",
            "mutation {publish(text:\"graphql\"){id traceId}}"
        ),
        send(&mut ws, json!({"text":"ws"}))
    );
    let two = two.unwrap().into_inner();
    assert_eq!(two.trace_id, TRACE);
    assert_eq!(three["data"]["publish"]["traceId"], TRACE);
    let mut seen = Vec::new();
    for index in 1..=4 {
        let wire = message(&mut ws).await;
        let msg = timeout(Duration::from_secs(4), stream.message())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(msg.id.ends_with(&format!(".a.{index}")));
        assert_eq!(wire["id"], msg.id);
        assert_eq!(wire["text"], msg.text);
        assert_eq!(wire["trace_id"], TRACE);
        assert_eq!(wire["author"], one["author"]);
        send(&mut ws, json!({"ack":msg.id})).await;
        seen.push(wire);
    }
    assert!(seen.contains(&one));
    assert!(seen.iter().any(|ev| ev["id"] == two.id));
    assert!(
        seen.iter()
            .any(|ev| ev["id"] == three["data"]["publish"]["id"])
    );
    assert!(seen.iter().any(|ev| ev["text"] == "ws"));
    let history = app
        .http
        .get(format!("{}/rooms/a/messages", app.base))
        .bearer_auth(token("reader"))
        .send()
        .await
        .unwrap()
        .json::<Vec<Value>>()
        .await
        .unwrap();
    assert_eq!(history, seen);
    let result = graph(&app, "a", "reader", "{ messages { id text traceId } }").await;
    for (i, event) in seen.iter().enumerate() {
        assert_eq!(result["data"]["messages"][i]["id"], event["id"]);
    }
    // A positive sentinel makes a cross-room delivery observable without a timer race.
    assert_eq!(
        app.post("b", "bob", "private")
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
    assert_eq!(message(&mut other).await["text"], "private");
    let sentinel = app.send("room a only").await;
    assert_eq!(message(&mut ws).await, sentinel);
    drop((ws, other, stream));
    app.active(0).await;
    app.finish().await;
}

#[tokio::test]
async fn grpc_deadlines_and_client_cancellation() {
    let app = Server::start().await;
    let mut grpc = client(&app).await;
    let mut req = watch("reader");
    req.set_timeout(Duration::from_millis(300));
    // Channel applies grpc-timeout locally before the server sees the request.
    // Keep the generated Tonic client and inspect the server's status over plain h2.
    let h2 = hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
        .http2_only(true)
        .build_http::<tonic::body::Body>();
    let mut wire = RoomsClient::with_origin(h2, app.base.parse().unwrap());
    let start = tokio::time::Instant::now();
    let err = timeout(Duration::from_secs(4), wire.next(req))
        .await
        .unwrap()
        .unwrap_err();
    assert!(start.elapsed() >= Duration::from_millis(300));
    assert_eq!(err.metadata().get("x-trace-id").unwrap(), TRACE);
    assert_eq!(err.code(), Code::DeadlineExceeded);
    app.active(0).await;
    let mut req = watch("reader");
    req.set_timeout(Duration::from_millis(750));
    let mut stream = grpc.watch(req).await.unwrap().into_inner();
    let event = app.send("before deadline").await;
    assert_eq!(stream.message().await.unwrap().unwrap().id, event["id"]);
    let status = timeout(Duration::from_secs(3), stream.message())
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(status.code(), Code::DeadlineExceeded);
    app.active(0).await;
    let mut replay = WatchRequest {
        room: "a".into(),
        after: Some(event["id"].as_str().unwrap().into()),
    };
    let later = app.send("next event").await;
    assert_eq!(
        grpc.next(rpc("reader", replay.clone()))
            .await
            .unwrap()
            .into_inner()
            .id,
        later["id"]
    );
    replay.after = None;
    let stream = grpc
        .watch(rpc("reader", replay))
        .await
        .unwrap()
        .into_inner();
    app.active(1).await;
    drop(stream);
    app.active(0).await;
    let mut invalid = watch("reader");
    invalid
        .metadata_mut()
        .insert("grpc-timeout", "1h".parse().unwrap());
    assert_eq!(
        grpc.next(invalid).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    app.finish().await;
}

#[tokio::test]
async fn graphql_bounds_and_one_author_batch_per_request() {
    let app = Server::start().await;
    for _ in 0..5 {
        app.send("a").await;
    }
    assert_eq!(
        app.post("a", "generated", "b")
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
    let query =
        "{ messages { id author {subject messageCount} copy: author {subject messageCount} } }";
    assert_eq!(app.gateway.author_batches(), 0);
    for expected in [1, 2] {
        let res = graph(&app, "a", "reader", query).await;
        assert!(res.get("errors").is_none(), "{res}");
        let items = res["data"]["messages"].as_array().unwrap();
        assert_eq!(items.len(), 6);
        for item in &items[..5] {
            assert_eq!(item["author"]["messageCount"], 5);
            assert_eq!(item["author"], item["copy"]);
        }
        assert_eq!(items[5]["author"]["messageCount"], 1);
        assert_ne!(items[0]["author"], items[5]["author"]);
        assert_eq!(app.gateway.author_batches(), expected);
    }
    for (query, code) in [
        (
            "{messages{previous{previous{previous{id}}}}}",
            "query_depth",
        ),
        (
            "{messages{a:text b:text c:text d:text e:text f:text g:text h:text i:text}}",
            "query_cost",
        ),
        (
            "{messages{ ...X }} fragment X on Entry { ...X }",
            "query_limit",
        ),
    ] {
        let res = graph(&app, "a", "reader", query).await;
        assert!(res["data"].is_null());
        assert_eq!(res["errors"][0]["extensions"]["code"], code, "{res}");
    }
    assert_eq!(app.gateway.author_batches(), 2);
    app.finish().await;
}

#[tokio::test]
async fn slow_socket_does_not_block_active_peer() {
    let app = Server::start().await;
    let mut slow = open(&app, "a", "reader").await.unwrap();
    let mut fast = open(&app, "a", "alice").await.unwrap();
    let first = app.send("initial").await;
    assert_eq!(message(&mut slow).await, first);
    assert_eq!(message(&mut fast).await, first);
    send(&mut fast, json!({"ack":first["id"]})).await;
    // The slow peer deliberately leaves a delivery unacknowledged.
    for i in 0..=framework::realtime::QUEUE {
        let ev = app.send(&i.to_string()).await;
        assert_eq!(message(&mut fast).await, ev);
        send(&mut fast, json!({"ack":ev["id"]})).await;
    }
    closed(&mut slow, 1013, "slow_consumer").await;
    app.active(1).await;
    let last = app.send("still live").await;
    assert_eq!(message(&mut fast).await, last);
    drop(fast);
    app.active(0).await;
    app.finish().await;
}

#[tokio::test]
async fn heartbeat_timeout_and_abrupt_drop() {
    let app = Server::start().await;
    let mut healthy = open(&app, "a", "reader").await.unwrap();
    let mut idle = open(&app, "a", "reader").await.unwrap();
    let abrupt = open(&app, "a", "alice").await.unwrap();
    app.active(3).await;
    drop(abrupt);
    app.active(2).await;
    for _ in 0..2 {
        assert!(matches!(receive(&mut healthy).await, Message::Ping(_)));
        healthy.flush().await.unwrap();
    }
    app.active(1).await;
    closed(&mut idle, 1001, "heartbeat_timeout").await;
    let live = app.send("pong accepted").await;
    assert_eq!(message(&mut healthy).await, live);
    drop(healthy);
    app.active(0).await;
    app.finish().await;
}

#[tokio::test]
async fn shutdown_drains_open_streams_and_upgrade() {
    let app = Server::start().await;
    let mut grpc = client(&app).await;
    let mut stream = grpc.watch(watch("reader")).await.unwrap().into_inner();
    let mut events = app.get("a", "alice").send().await.unwrap();
    let mut ws = open(&app, "a", "reader").await.unwrap();
    app.active(3).await;
    assert!(app.gateway.tasks() > 0);
    let addr = app.base.clone();
    app.finish().await;
    closed(&mut ws, 1001, "shutdown").await;
    assert!(events.chunk().await.unwrap().is_none());
    assert_eq!(
        stream.message().await.unwrap_err().code(),
        Code::Unavailable
    );
    assert!(
        TcpStream::connect(addr.trim_start_matches("http://"))
            .await
            .is_err()
    );
}
