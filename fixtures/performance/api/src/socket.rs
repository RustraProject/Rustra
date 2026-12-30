//! One recipient per connection. Both implementations retain 64 messages and queue 8.
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Response,
};

pub async fn upgrade(ws: WebSocketUpgrade) -> Response {
    ws.max_frame_size(32768)
        .max_message_size(32768)
        .on_upgrade(echo)
}

#[cfg(feature = "framework")]
pub fn identity(writer: bool) -> rustra::security::authorization::Identity {
    rustra::security::authorization::Identity {
        subject: "ada".into(),
        tenant: Some("demo".into()),
        expires_at: 4_102_444_800,
        roles: [if writer { "writer" } else { "reader" }.to_owned()].into(),
        scopes: ["records".into()].into(),
    }
}

#[cfg(feature = "framework")]
async fn echo(mut socket: WebSocket) {
    use rustra::realtime::{Caller, Rooms};
    let caller = Caller {
        identity: identity(true),
        trace_id: "demo".into(),
    };
    let rooms = Rooms::new(["demo"]).expect("valid room");
    let mut sub = rooms
        .subscribe(&caller, "demo", None)
        .expect("one subscriber");
    while let Some(Ok(Message::Text(text))) = socket.recv().await {
        if rooms.publish(&caller, "demo", &text).is_err() {
            break;
        }
        let Ok(value) = sub.next().await else { break };
        if socket
            .send(Message::Text(value.text.clone().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}

#[cfg(not(feature = "framework"))]
async fn echo(mut socket: WebSocket) {
    use std::{collections::VecDeque, sync::Arc};
    let (queue, mut sub) = tokio::sync::mpsc::channel(8);
    let mut history = VecDeque::new();
    while let Some(Ok(Message::Text(text))) = socket.recv().await {
        if text.len() > 4096 || text.trim().is_empty() {
            break;
        }
        let value = Arc::new(text.to_string());
        history.push_back(value.clone());
        if history.len() > 64 {
            history.pop_front();
        }
        if queue.try_send(value).is_err() {
            break;
        }
        let Some(item) = sub.recv().await else { break };
        if socket
            .send(Message::Text(item.as_str().into()))
            .await
            .is_err()
        {
            break;
        }
    }
}
