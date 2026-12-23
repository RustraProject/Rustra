//! One-way SSE over the room journal. Missing cursors subscribe to future messages only.
use crate::{Error, Gateway};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{
        IntoResponse,
        sse::{Event, KeepAlive, Sse},
    },
};

pub const LAST_EVENT_ID: &str = "last-event-id";
pub const EVENT_NAME: &str = "message";

pub(crate) async fn events(
    State(app): State<Gateway>,
    Path(room): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Error> {
    let caller = app.authenticate(&headers).await?;
    let mut ids = headers.get_all(LAST_EVENT_ID).iter();
    let after = ids
        .next()
        .map(|value| value.to_str().map_err(|_| Error::Invalid))
        .transpose()?;
    if ids.next().is_some() {
        return Err(Error::Invalid);
    }
    let mut subscription = app.rooms.subscribe(&caller, &room, after)?;
    let output = async_stream::stream! {
        while let Ok(message) = subscription.next().await {
            yield Event::default().event(EVENT_NAME).id(&message.id).json_data(message.as_ref());
        }
    };
    Ok(Sse::new(output).keep_alive(KeepAlive::default()))
}
