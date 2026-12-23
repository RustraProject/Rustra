//! One acknowledged message in flight per socket, plus the bounded live queue.
use crate::{Caller, Error, Gateway, Subscription};
use axum::{
    extract::{
        Path, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
    },
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior, interval_at, timeout};

pub const HEARTBEAT: Duration = Duration::from_secs(3);
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Command {
    Ack { ack: String },
    Publish { text: String },
}

pub(crate) async fn upgrade(
    State(app): State<Gateway>,
    Path(room): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    let caller = app.authenticate(&headers).await?;
    let sub = app.rooms.subscribe(&caller, &room, None)?;
    // Reserve before returning HTTP 101. Dropping a failed upgrade releases both guards.
    let guard = app.tasks.token();
    Ok(ws
        .max_message_size(32 * 1024)
        .max_frame_size(32 * 1024)
        .on_upgrade(move |mut socket| async move {
            let _guard = guard;
            if let Some((code, reason)) = run(&app, &caller, &room, sub, &mut socket).await {
                let frame = CloseFrame {
                    code,
                    reason: reason.into(),
                };
                let _ = timeout(WRITE_TIMEOUT, socket.send(Message::Close(Some(frame)))).await;
            }
        }))
}

async fn run(
    app: &Gateway,
    caller: &Caller,
    room: &str,
    mut sub: Subscription,
    socket: &mut WebSocket,
) -> Option<(u16, &'static str)> {
    let mut tick = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut outstanding = None;
    let mut ping = None;
    let mut counter = 0u64;
    let lag = sub.lag.clone();
    let expiry = tokio::time::sleep(caller.remaining().ok()?);
    tokio::pin!(expiry);
    loop {
        let output = tokio::select! {
            biased;
            _ = app.rooms.stopped() => return Some((1001, "shutdown")),
            _ = &mut expiry => return Some((1008, "unauthenticated")),
            _ = lag.cancelled() => return Some((1013, "slow_consumer")),
            _ = tick.tick() => {
                if ping.is_some() {
                    return Some((1001, "heartbeat_timeout"));
                }
                counter = counter.wrapping_add(1);
                let nonce = counter.to_be_bytes();
                ping = Some(nonce);
                Message::Ping(nonce.to_vec().into())
            }
            event = sub.next(), if outstanding.is_none() => {
                let event = match event {
                    Ok(event) => event,
                    Err(Error::Lagged) => return Some((1013, "slow_consumer")),
                    Err(Error::Closed) => return Some((1001, "shutdown")),
                    Err(_) => return Some((1008, "unauthenticated")),
                };
                outstanding = Some(event.id.clone());
                Message::Text(serde_json::to_string(event.as_ref()).ok()?.into())
            }
            frame = socket.recv() => match frame?.ok()? {
                Message::Close(_) => return None,
                Message::Pong(data) => {
                    if ping.as_ref().is_some_and(|nonce| nonce.as_slice() == data.as_ref()) {
                        ping = None;
                    }
                    continue;
                }
                Message::Ping(_) => continue, // Tungstenite queues the matching pong.
                Message::Binary(_) => return Some((1003, "text_required")),
                Message::Text(raw) => match serde_json::from_str::<Command>(&raw) {
                    Ok(Command::Ack { ack }) if outstanding.as_ref() == Some(&ack) => {
                        outstanding = None;
                        continue;
                    }
                    Ok(Command::Publish { text }) => match app.rooms.publish(caller, room, &text) {
                        Ok(_) => continue,
                        Err(Error::Forbidden) => return Some((1008, "forbidden")),
                        Err(Error::Invalid) => return Some((1007, "invalid_input")),
                        Err(_) => return Some((1008, "unauthorized")),
                    },
                    _ => return Some((1007, "invalid_input")),
                },
            }
        };
        timeout(WRITE_TIMEOUT, socket.send(output))
            .await
            .ok()?
            .ok()?;
    }
}
