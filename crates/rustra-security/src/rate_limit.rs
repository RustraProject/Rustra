//! Fixed-window, process-local admission control. Saturated maps reject new keys.
use axum::http::HeaderMap;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    net::IpAddr,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub struct Limits {
    pub(crate) requests: u32,
    pub(crate) window: Duration,
    trusted: HashSet<IpAddr>,
}
impl Limits {
    pub fn new(requests: u32, window: Duration) -> Result<Self, crate::Error> {
        if requests == 0 || window.is_zero() || window > Duration::from_secs(86400) {
            return Err(crate::Error::Config);
        }
        Ok(Self {
            requests,
            window,
            trusted: HashSet::new(),
        })
    }
    /// Trust only the rightmost forwarded address from an explicitly trusted TCP peer.
    #[must_use]
    pub fn trust_proxy(mut self, peer: IpAddr) -> Self {
        self.trusted.insert(peer);
        self
    }
    pub(crate) fn address(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        if !self.trusted.contains(&peer) {
            return peer;
        }
        crate::single(headers, "x-forwarded-for")
            .ok()
            .flatten()
            .and_then(|s| s.rsplit(',').next())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(peer)
    }
}
impl Default for Limits {
    fn default() -> Self {
        Self::new(120, Duration::from_secs(60)).unwrap()
    }
}

impl<K> Default for Windows<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}
pub(crate) struct Windows<K>(HashMap<K, (Instant, u32)>);
impl<K: Eq + Hash> Windows<K> {
    pub(crate) fn admit(&mut self, key: K, count: u32, window: Duration, now: Instant) -> bool {
        if self.0.len() >= 8192 && !self.0.contains_key(&key) {
            self.0.retain(|_, (end, _)| *end > now);
            if self.0.len() >= 8192 {
                return false;
            }
        }
        let entry = self.0.entry(key).or_insert((now + window, 0));
        if entry.0 <= now {
            *entry = (now + window, 0)
        }
        if entry.1 >= count {
            return false;
        }
        entry.1 += 1;
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_connections_ignore_forwarded_identity() {
        let peer = "127.0.0.1".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "192.0.2.1, 192.0.2.2".parse().unwrap());
        assert_eq!(Limits::default().address(peer, &h), peer);
        let trusted = Limits::default().trust_proxy(peer);
        assert_eq!(trusted.address(peer, &h).to_string(), "192.0.2.2");
        h.append("x-forwarded-for", "192.0.2.3".parse().unwrap());
        assert_eq!(trusted.address(peer, &h), peer);
    }
    #[test]
    fn atomic_window_boundary() {
        let mut map = Windows::default();
        let t = Instant::now();
        let window = Duration::from_secs(5);
        assert!(map.admit(1, 1, window, t));
        assert!(!map.admit(1, 1, window, t));
        assert!(map.admit(1, 1, window, t + window));
    }
}
