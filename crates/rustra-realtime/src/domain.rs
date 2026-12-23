use rustra_security::authorization::{Identity, Params, Policy};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub const HISTORY: usize = 64;
pub const QUEUE: usize = 8;
pub const MAX_SUBSCRIBERS: usize = 128;
pub const MAX_TEXT: usize = 4096;

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub id: String,
    pub room: String,
    pub author: String,
    pub text: String,
    pub trace_id: String,
}

/// A verified principal and the trace of the originating request or upgrade.
#[derive(Clone)]
pub struct Caller {
    pub identity: Identity,
    pub trace_id: String,
}

impl Caller {
    pub(crate) fn remaining(&self) -> Result<Duration, Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Unauthenticated)?;
        Duration::from_secs(self.identity.expires_at)
            .checked_sub(now)
            .filter(|t| !t.is_zero())
            .ok_or(Error::Unauthenticated)
    }
    pub(crate) fn check(&self, room: &str, write: bool) -> Result<(), Error> {
        self.remaining()?;
        let read = Policy::authenticated().scope("records").tenant("room");
        let policy = if write { read.role("writer") } else { read };
        if !policy.permits(
            &self.identity,
            &Params::from([("room".into(), room.into())]),
        ) {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("unauthenticated")]
    Unauthenticated,
    #[error("forbidden")]
    Forbidden,
    #[error("invalid_input")]
    Invalid,
    #[error("unknown_room")]
    Missing,
    #[error("cursor_expired")]
    Expired,
    #[error("subscriber_limit")]
    Full,
    #[error("slow_consumer")]
    Lagged,
    #[error("unavailable")]
    Unavailable,
    #[error("closed")]
    Closed,
}

struct Sink {
    tx: mpsc::Sender<Arc<Event>>,
    lag: CancellationToken,
}
#[derive(Default)]
struct Room {
    sequence: u64,
    history: VecDeque<Arc<Event>>,
    sinks: HashMap<u64, Sink>,
}
struct Registry {
    rooms: HashMap<String, Room>,
    next: u64,
}

struct Inner {
    registry: Mutex<Registry>,
    epoch: String,
    pub(crate) stop: CancellationToken,
}
/// One bounded journal per configured tenant. No lock is held across an await.
#[derive(Clone)]
pub struct Rooms(Arc<Inner>);
impl Rooms {
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Self, Error> {
        let mut rooms = HashMap::new();
        for name in names {
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || rooms.insert(name.to_owned(), Room::default()).is_some()
            {
                return Err(Error::Invalid);
            }
        }
        if rooms.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(Self(Arc::new(Inner {
            registry: Mutex::new(Registry { rooms, next: 0 }),
            epoch: uuid::Uuid::new_v4().simple().to_string(),
            stop: CancellationToken::new(),
        })))
    }
    fn lock(&self) -> Result<MutexGuard<'_, Registry>, Error> {
        let registry = self.0.registry.lock().map_err(|_| Error::Unavailable)?;
        if self.0.stop.is_cancelled() {
            return Err(Error::Closed);
        }
        Ok(registry)
    }
    pub fn history(&self, user: &Caller, room: &str) -> Result<Vec<Event>, Error> {
        user.check(room, false)?;
        Ok(self
            .lock()?
            .rooms
            .get(room)
            .ok_or(Error::Missing)?
            .history
            .iter()
            .map(|ev| ev.as_ref().clone())
            .collect())
    }
    pub fn publish(&self, user: &Caller, room: &str, text: &str) -> Result<Event, Error> {
        user.check(room, true)?;
        if text.len() > MAX_TEXT || text.trim().is_empty() {
            return Err(Error::Invalid);
        }
        let mut reg = self.lock()?;
        let channel = reg.rooms.get_mut(room).ok_or(Error::Missing)?;
        channel.sequence = channel.sequence.checked_add(1).ok_or(Error::Full)?;
        let event = Arc::new(Event {
            id: format!("{}.{room}.{}", self.0.epoch, channel.sequence),
            room: room.into(),
            author: user.identity.subject.clone(),
            text: text.into(),
            trace_id: user.trace_id.clone(),
        });
        if channel.history.len() == HISTORY {
            channel.history.pop_front();
        }
        channel.history.push_back(event.clone());
        // Commit, sequence assignment and nonblocking fan-out share one linearization point.
        channel.sinks.retain(|_, sink| {
            if sink.tx.try_send(event.clone()).is_ok() {
                true
            } else {
                sink.lag.cancel();
                false
            }
        });
        Ok(event.as_ref().clone())
    }
    /// Snapshot replay and join the live stream in the same critical section.
    pub fn subscribe(
        &self,
        user: &Caller,
        room: &str,
        after: Option<&str>,
    ) -> Result<Subscription, Error> {
        user.check(room, false)?;
        let mut reg = self.lock()?;
        reg.next = reg.next.checked_add(1).ok_or(Error::Full)?;
        let key = reg.next;
        let channel = reg.rooms.get_mut(room).ok_or(Error::Missing)?;
        if channel.sinks.len() >= MAX_SUBSCRIBERS {
            return Err(Error::Full);
        }
        let mut replay = VecDeque::new();
        if let Some(cursor) = after {
            let mut fields = cursor.split('.');
            let epoch = fields.next().ok_or(Error::Invalid)?;
            if fields.next() != Some(room) {
                return Err(Error::Invalid);
            }
            let raw = fields.next().ok_or(Error::Invalid)?;
            let id = raw.parse::<u64>().map_err(|_| Error::Invalid)?;
            if fields.next().is_some()
                || id == 0
                || raw != id.to_string()
                || epoch.len() != 32
                || !epoch.bytes().all(|v| v.is_ascii_hexdigit())
            {
                return Err(Error::Invalid);
            }
            if epoch != self.0.epoch {
                return Err(Error::Expired);
            }
            let count = channel.sequence.checked_sub(id).ok_or(Error::Invalid)?;
            let start = (channel.history.len() as u64)
                .checked_sub(count)
                .ok_or(Error::Expired)?;
            replay.extend(channel.history.iter().skip(start as usize).cloned());
        }
        let (tx, rx) = mpsc::channel(QUEUE);
        let lag = CancellationToken::new();
        channel.sinks.insert(
            key,
            Sink {
                tx,
                lag: lag.clone(),
            },
        );
        Ok(Subscription {
            service: self.clone(),
            key,
            room: room.into(),
            user: user.clone(),
            rx,
            replay,
            lag,
        })
    }
    pub fn active(&self) -> usize {
        self.0
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rooms
            .values()
            .map(|c| c.sinks.len())
            .sum()
    }
    pub fn shutdown(&self) {
        let mut reg = self.0.registry.lock().unwrap_or_else(|e| e.into_inner());
        self.0.stop.cancel();
        for channel in reg.rooms.values_mut() {
            channel.sinks.clear();
        }
    }
    pub(crate) async fn stopped(&self) {
        self.0.stop.cancelled().await;
    }
}

/// Dropping a subscription removes its sender even when the room is idle.
pub struct Subscription {
    service: Rooms,
    room: String,
    key: u64,
    user: Caller,
    rx: mpsc::Receiver<Arc<Event>>,
    replay: VecDeque<Arc<Event>>,
    pub(crate) lag: CancellationToken,
}
impl Subscription {
    /// Any error is terminal, including credential expiry during an idle wait.
    pub async fn next(&mut self) -> Result<Arc<Event>, Error> {
        let result = self.receive().await;
        if result.is_err() {
            self.unregister();
        }
        result
    }
    async fn receive(&mut self) -> Result<Arc<Event>, Error> {
        let remaining = self.user.remaining()?;
        let ev = tokio::select! {
            biased;
            _ = self.service.stopped() => return Err(Error::Closed),
            _ = self.lag.cancelled() => return Err(Error::Lagged),
            _ = tokio::time::sleep(remaining) => return Err(Error::Unauthenticated),
            item = async {
                match self.replay.pop_front() {
                    Some(event) => Some(event),
                    None => self.rx.recv().await,
                }
            } => item.ok_or(Error::Closed)?,
        };
        self.user.remaining()?;
        Ok(ev)
    }
    fn unregister(&self) {
        if let Ok(mut reg) = self.service.0.registry.lock()
            && let Some(channel) = reg.rooms.get_mut(&self.room)
        {
            channel.sinks.remove(&self.key);
        }
    }
}
impl Drop for Subscription {
    fn drop(&mut self) {
        self.unregister();
    }
}
