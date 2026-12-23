use crate::{Caller, Error, Event, Gateway};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use rustra_error::ApiError;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Publish {
    pub text: String,
}

impl Gateway {
    pub(crate) async fn authenticate(&self, headers: &HeaderMap) -> Result<Caller, Error> {
        let mut credentials = headers.get_all(header::AUTHORIZATION).iter();
        let (scheme, token) = credentials
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .ok_or(Error::Unauthenticated)?;
        if credentials.next().is_some()
            || !scheme.eq_ignore_ascii_case("bearer")
            || token.is_empty()
            || token.contains(char::is_whitespace)
        {
            return Err(Error::Unauthenticated);
        }
        let identity = self.authority.verify(token).await.map_err(|e| match e {
            rustra_security::Error::Invalid => Error::Unauthenticated,
            _ => Error::Unavailable,
        })?;
        let trace_id = rustra_observability::tracing::current()
            .ok_or(Error::Unavailable)?
            .trace_id;
        Ok(Caller { identity, trace_id })
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        use StatusCode as S;
        let (status, code) = match self {
            Error::Unauthenticated => (S::UNAUTHORIZED, "unauthenticated"),
            Error::Forbidden => (S::FORBIDDEN, "forbidden"),
            Error::Invalid => (S::BAD_REQUEST, "invalid_input"),
            Error::Missing => (S::NOT_FOUND, "unknown_room"),
            Error::Expired => (S::GONE, "cursor_expired"),
            Error::Full | Error::Lagged => (S::TOO_MANY_REQUESTS, "subscriber_limit"),
            Error::Closed | Error::Unavailable => (S::SERVICE_UNAVAILABLE, "unavailable"),
        };
        let mut res = ApiError::new(status, code).into_response();
        if status == S::UNAUTHORIZED {
            res.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                header::HeaderValue::from_static("Bearer"),
            );
        }
        res
    }
}
async fn history(
    State(app): State<Gateway>,
    Path(room): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Vec<Event>>, Error> {
    let caller = app.authenticate(&headers).await?;
    app.rooms.history(&caller, &room).map(Json)
}
async fn publish(
    State(app): State<Gateway>,
    Path(room): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Publish>,
) -> Result<rustra_error::Created<Event>, Error> {
    let caller = app.authenticate(&headers).await?;
    app.rooms
        .publish(&caller, &room, &input.text)
        .map(rustra_error::Created)
}

pub(crate) fn router(app: Gateway) -> Router {
    let routes = Router::new().route("/rooms/{room}/messages", get(history).post(publish));
    #[cfg(feature = "sse")]
    let routes = routes.route("/rooms/{room}/events", get(crate::sse::events));
    #[cfg(feature = "websocket")]
    let routes = routes.route("/rooms/{room}/ws", get(crate::websocket::upgrade));
    let routes = rustra_error::protect(routes.with_state(app.clone()), 32 * 1024);
    #[cfg(feature = "graphql")]
    let routes = routes.merge(crate::graphql::router(app.clone()));
    #[cfg(feature = "grpc")]
    let routes = routes.merge(crate::grpc::router(app.clone()));
    app.telemetry.instrument(routes)
}
