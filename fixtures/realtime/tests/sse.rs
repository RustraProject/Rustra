mod common;
use common::*;
use serde_json::Value;
use tokio::time::{Duration, timeout};

struct Reader(reqwest::Response, Vec<u8>);
impl Reader {
    async fn read(&mut self) -> Value {
        timeout(Duration::from_secs(4), async {
            loop {
                if let Some(at) = self.1.windows(2).position(|s| s == b"\n\n") {
                    let bytes = self.1.drain(..at + 2).collect::<Vec<_>>();
                    let frame = std::str::from_utf8(&bytes).unwrap();
                    if frame.starts_with(':') {
                        continue;
                    }
                    let field = |key: &str| {
                        frame
                            .lines()
                            .find_map(|line| line.strip_prefix(key))
                            .unwrap()
                            .trim_start()
                    };
                    assert_eq!(field("event:"), "message");
                    let data: Value = serde_json::from_str(field("data:")).unwrap();
                    assert_eq!(field("id:"), data["id"]);
                    assert_eq!(data["trace_id"], TRACE);
                    return data;
                }
                self.1.extend(self.0.chunk().await.unwrap().unwrap());
                assert!(self.1.len() < 128 * 1024);
            }
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn sse_order_resume_and_release() {
    let app = Server::start().await;
    let res = app.get("a", "reader").send().await.unwrap();
    assert_eq!(res.headers()["content-type"], "text/event-stream");
    assert_eq!(res.headers()["x-trace-id"], TRACE);
    let mut stream = Reader(res, vec![]);
    let first = app.send("one\nline two").await;
    let second = app.send("two").await;
    assert_ne!(first["id"], second["id"]);
    assert_eq!(stream.read().await, first);
    assert_eq!(stream.read().await, second);
    drop(stream);
    app.active(0).await;
    let third = app.send("while disconnected").await;
    let id = second["id"].as_str().unwrap();
    let res = app
        .get("a", "reader")
        .header("Last-Event-ID", id)
        .send()
        .await
        .unwrap();
    let mut resumed = Reader(res, vec![]);
    let fourth = app.send("live").await;
    assert_eq!(resumed.read().await, third);
    assert_eq!(resumed.read().await, fourth);
    drop(resumed);
    app.active(0).await;
    for (room, user, cursor, expected) in [
        ("a", "bob", id, 403),
        ("a", "reader", "invalid", 400),
        ("b", "bob", id, 400),
        (
            "a",
            "reader",
            &format!("{}.100", id.rsplit_once('.').unwrap().0),
            400,
        ),
    ] {
        let res = app
            .get(room, user)
            .header("last-event-id", cursor)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), expected);
        assert_eq!(res.json::<Value>().await.unwrap()["trace_id"], TRACE);
    }
    let dup = app
        .get("a", "reader")
        .header("last-event-id", id)
        .header("last-event-id", id)
        .send()
        .await
        .unwrap();
    assert_eq!(dup.status(), 400);
    for _ in 0..framework::realtime::HISTORY {
        app.send("expire").await;
    }
    assert_eq!(
        app.get("a", "reader")
            .header("last-event-id", id)
            .send()
            .await
            .unwrap()
            .status(),
        410
    );
    app.active(0).await;
    app.finish().await;
}
