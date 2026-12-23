//! Tonic client and HTTP/2 service generated from proto/rooms.proto.
use crate::{Caller, Error, Event, Gateway};
use axum::{
    Router,
    extract::{Request as HttpRequest, State},
    http::HeaderMap,
    middleware::{Next, from_fn_with_state},
    response::Response as HttpResponse,
};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};
use tonic::{Request, Response, Status, codegen::BoxStream};

tonic::include_proto!("rustra.rooms.v1");

#[derive(Clone, Copy)]
struct Deadline(Instant);

fn timeout_header(headers: &HeaderMap) -> Option<Duration> {
    let mut values = headers.get_all("grpc-timeout").iter();
    let Some(value) = values.next() else {
        return Some(Duration::from_secs(3600));
    };
    let raw = value.to_str().ok()?.as_bytes();
    if values.next().is_some() || !(2..=9).contains(&raw.len()) {
        return None;
    }
    let (&unit, digits) = raw.split_last()?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = std::str::from_utf8(digits).ok()?.parse::<u64>().ok()?;
    Some(
        match unit {
            b'H' => Duration::from_secs(3600 * n),
            b'M' => Duration::from_secs(60 * n),
            b'S' => Duration::from_secs(n),
            b'm' => Duration::from_millis(n),
            b'u' => Duration::from_micros(n),
            b'n' => Duration::from_nanos(n),
            _ => return None,
        }
        .min(Duration::from_secs(86400)),
    )
}

fn expired() -> Status {
    Status::deadline_exceeded("deadline_exceeded")
}
fn status(err: Error) -> Status {
    let code = err.to_string();
    match err {
        Error::Forbidden => Status::permission_denied(code),
        Error::Unauthenticated => Status::unauthenticated(code),
        Error::Invalid => Status::invalid_argument(code),
        Error::Missing => Status::not_found(code),
        Error::Expired => Status::out_of_range(code),
        Error::Full | Error::Lagged => Status::resource_exhausted(code),
        Error::Unavailable | Error::Closed => Status::unavailable(code),
    }
}
async fn boundary(State(app): State<Gateway>, mut req: HttpRequest, next: Next) -> HttpResponse {
    let Some(duration) = timeout_header(req.headers()) else {
        return Status::invalid_argument("invalid_timeout").into_http();
    };
    if duration.is_zero() {
        return expired().into_http();
    }
    let end = Instant::now() + duration;
    let call = async {
        let caller = match app.authenticate(req.headers()).await {
            Ok(c) => c,
            Err(e) => return status(e).into_http(),
        };
        req.extensions_mut().insert(caller);
        req.extensions_mut().insert(Deadline(end));
        next.run(req).await
    };
    tokio::select! {
        biased;
        _ = app.rooms.stopped() => status(Error::Closed).into_http(),
        _ = tokio::time::sleep_until(end) => expired().into_http(),
        res = call => res,
    }
}
pub(crate) fn router(app: Gateway) -> Router {
    let service =
        rooms_server::RoomsServer::new(Rpc(app.rooms.clone())).max_decoding_message_size(32 * 1024);
    Router::new()
        .route_service("/rustra.rooms.v1.Rooms/{*method}", service)
        .layer(from_fn_with_state(app, boundary))
}

impl From<&Event> for Message {
    fn from(ev: &Event) -> Self {
        Self {
            id: ev.id.clone(),
            room: ev.room.clone(),
            author: ev.author.clone(),
            text: ev.text.clone(),
            trace_id: ev.trace_id.clone(),
        }
    }
}
struct Rpc(crate::Rooms);

fn context<T>(request: &Request<T>) -> Result<(&Caller, Instant), Error> {
    let ext = request.extensions();
    let deadline = ext.get::<Deadline>().ok_or(Error::Unavailable)?;
    Ok((
        ext.get::<Caller>().ok_or(Error::Unauthenticated)?,
        deadline.0,
    ))
}

#[tonic::async_trait]
impl rooms_server::Rooms for Rpc {
    async fn publish(&self, req: Request<PublishRequest>) -> Result<Response<Message>, Status> {
        let (user, end) = context(&req).map_err(status)?;
        if end <= Instant::now() {
            return Err(expired());
        }
        let input = req.get_ref();
        let event = self
            .0
            .publish(user, &input.room, &input.text)
            .map_err(status)?;
        Ok(Response::new(Message::from(&event)))
    }
    async fn next(&self, req: Request<WatchRequest>) -> Result<Response<Message>, Status> {
        let (user, end) = context(&req).map_err(status)?;
        let input = req.get_ref();
        let mut sub = self
            .0
            .subscribe(user, &input.room, input.after.as_deref())
            .map_err(status)?;
        let event = timeout_at(end, sub.next())
            .await
            .map_err(|_| expired())?
            .map_err(status)?;
        Ok(Response::new(Message::from(event.as_ref())))
    }
    type WatchStream = BoxStream<Message>;
    async fn watch(
        &self,
        req: Request<WatchRequest>,
    ) -> Result<Response<Self::WatchStream>, Status> {
        let (user, end) = context(&req).map_err(status)?;
        let input = req.get_ref();
        let mut sub = self
            .0
            .subscribe(user, &input.room, input.after.as_deref())
            .map_err(status)?;
        let output = async_stream::try_stream! {
            loop {
                // Response headers end the unary timeout layer. Carry its original
                // absolute deadline through every poll of the response body.
                let event = tokio::select! {
                    biased;
                    _ = tokio::time::sleep_until(end) => Err(expired()),
                    value = sub.next() => value.map_err(status),
                }?;
                yield Message::from(event.as_ref());
            }
        };
        Ok(Response::new(Box::pin(output)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grpc_timeout_units_are_case_sensitive_and_bounded() {
        for (raw, expected) in [
            ("1H", 3_600_000_000_000),
            ("2M", 120_000_000_000),
            ("5S", 5_000_000_000),
            ("6m", 6_000_000),
            ("7u", 7000),
            ("8n", 8),
            ("0S", 0),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("grpc-timeout", raw.parse().unwrap());
            assert_eq!(
                timeout_header(&headers),
                Some(Duration::from_nanos(expected))
            );
            headers.append("grpc-timeout", raw.parse().unwrap());
            assert_eq!(timeout_header(&headers), None);
        }
        for raw in ["1h", "+1S", "999999999S", "ms", ""] {
            let mut headers = HeaderMap::new();
            headers.insert("grpc-timeout", raw.parse().unwrap());
            assert_eq!(timeout_header(&headers), None);
        }
    }
}
