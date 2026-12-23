//! Structured events exclude headers, parameters, request bodies, credentials and provider errors.
use serde::Serialize;
use std::{collections::VecDeque, sync::Mutex};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allowed,
    Unauthenticated,
    Forbidden,
    RateLimited,
    BadOrigin,
    Csrf,
    Duplicate,
    Invalid,
    Login,
    Logout,
    Unavailable,
    Preflight,
}

#[derive(Serialize, Clone, Debug)]
pub struct Event {
    pub timestamp: u64,
    pub decision: Decision,
    pub status: u16,
    /// Only a static route template, never the incoming URL.
    pub operation: Option<&'static str>,
}

pub trait Audit: Send + Sync + 'static {
    fn record(&self, event: Event);
}

pub struct Journal(Mutex<VecDeque<Event>>);
impl Default for Journal {
    fn default() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }
}
impl Journal {
    pub fn snapshot(&self) -> Vec<Event> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
}
impl Audit for Journal {
    fn record(&self, event: Event) {
        let mut events = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if events.len() >= 1024 {
            events.pop_front();
        }
        events.push_back(event);
    }
}
