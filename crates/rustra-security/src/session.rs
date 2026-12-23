//! Server-side sessions with opaque, host-only cookies and synchronizer tokens.
use crate::{Error, authorization::Identity, now};
use axum::http::{HeaderMap, header};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{TryRng, rngs::SysRng};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use subtle::ConstantTimeEq;

pub const COOKIE: &str = "__Host-rustra";
pub(crate) const FLOW: &str = "__Host-rustra-flow";

pub(crate) fn random() -> Result<String, Error> {
    let mut bytes = [0; 32];
    SysRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| Error::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn set_cookie(name: &str, value: &str, age: u64) -> String {
    let site = if name == FLOW { "Lax" } else { "Strict" };
    format!("{name}={value}; Path=/; Max-Age={age}; Secure; HttpOnly; SameSite={site}")
}

pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, Error> {
    let mut found = None;
    for header in headers.get_all(header::COOKIE) {
        for entry in header.to_str().map_err(|_| Error::Invalid)?.split(';') {
            if let Some((key, value)) = entry.trim().split_once('=')
                && key.trim() == name
                && (value.is_empty() || value.len() > 128 || found.replace(value).is_some())
            {
                return Err(Error::Invalid);
            }
        }
    }
    Ok(found)
}

#[derive(Clone)]
pub(crate) struct Session {
    pub identity: Identity,
    pub csrf: String,
    expires: u64,
}

impl Session {
    pub fn matches(&self, value: &str) -> bool {
        bool::from(self.csrf.as_bytes().ct_eq(value.as_bytes()))
    }
}

fn digest(id: &str) -> [u8; 32] {
    Sha256::digest(id.as_bytes()).into()
}

#[derive(Default)]
pub(crate) struct Store(HashMap<[u8; 32], Session>);
impl Store {
    pub fn create(
        &mut self,
        identity: Identity,
        previous: Option<&str>,
    ) -> Result<(String, String), Error> {
        let time = now();
        let ttl = identity.expires_at.saturating_sub(time).min(1800);
        if ttl == 0 {
            return Err(Error::Invalid);
        }
        let id = random()?;
        let csrf = random()?;
        if let Some(old) = previous {
            self.remove(old);
        }
        if self.0.len() >= 4096 {
            self.0.retain(|_, s| s.expires > time);
            if self.0.len() >= 4096 {
                return Err(Error::Unavailable);
            }
        }
        self.0.insert(
            digest(&id),
            Session {
                identity,
                csrf: csrf.clone(),
                expires: time + ttl,
            },
        );
        Ok((set_cookie(COOKIE, &id, ttl), csrf))
    }
    pub fn get(&mut self, id: &str) -> Result<Session, Error> {
        let key = digest(id);
        if let Some(s) = self.0.get(&key)
            && s.expires > now()
        {
            return Ok(s.clone());
        }
        self.0.remove(&key);
        Err(Error::Invalid)
    }
    pub fn remove(&mut self, id: &str) {
        self.0.remove(&digest(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_tokens_encode_32_bytes_without_padding() {
        let token = random().unwrap();
        assert_eq!(token.len(), 43);
        assert_eq!(URL_SAFE_NO_PAD.decode(token).unwrap().len(), 32);
    }

    #[test]
    fn rotation_and_deletion_invalidate_old_cookies() {
        let mut store = Store::default();
        let user = Identity {
            subject: "u".into(),
            tenant: None,
            roles: Default::default(),
            scopes: Default::default(),
            expires_at: now() + 120,
        };
        let (cookie1, csrf) = store.create(user.clone(), None).unwrap();
        let id = cookie1
            .split_once('=')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap();
        assert!(store.get(id).unwrap().matches(&csrf));
        assert!(!store.get(id).unwrap().matches("bad"));
        let (cookie2, _) = store.create(user, Some(id)).unwrap();
        assert!(store.get(id).is_err());
        let next = cookie2
            .split_once('=')
            .unwrap()
            .1
            .split(';')
            .next()
            .unwrap();
        assert_ne!(next, id);
        store.remove(next);
        assert!(store.get(next).is_err());
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            format!("{COOKIE}=one; {COOKIE}=two").parse().unwrap(),
        );
        assert!(cookie(&h, COOKIE).is_err());
    }
}
