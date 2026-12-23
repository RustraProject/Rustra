//! Exact origin allowlists with credentialed CORS and narrow preflight responses.
use crate::{Error, oauth2::endpoint, single};
use axum::http::{HeaderMap, HeaderValue, header};
use std::collections::BTreeSet;

#[derive(Default, Clone)]
pub struct Origins(BTreeSet<String>);
impl Origins {
    pub fn allow(mut self, origin: &str) -> Result<Self, Error> {
        let url = endpoint(origin, true)?;
        if url.origin().ascii_serialization() != origin {
            return Err(Error::Config);
        }
        self.0.insert(origin.into());
        Ok(self)
    }
    pub(crate) fn check(&self, h: &HeaderMap) -> Result<Option<HeaderValue>, Error> {
        match single(h, "origin")? {
            Some(origin) if self.0.contains(origin) => Ok(Some(
                HeaderValue::from_str(origin).map_err(|_| Error::Invalid)?,
            )),
            Some(_) => Err(Error::Invalid),
            None => Ok(None),
        }
    }
}

const HEADERS: &str = "authorization, content-type, x-csrf-token, idempotency-key";
pub(crate) fn valid_headers(headers: &HeaderMap) -> bool {
    match single(headers, "access-control-request-headers") {
        Ok(Some(value)) => value.split(',').all(|name| {
            HEADERS
                .split(", ")
                .any(|v| v.eq_ignore_ascii_case(name.trim()))
        }),
        Ok(None) => true,
        Err(_) => false,
    }
}
pub(crate) fn decorate(
    h: &mut HeaderMap,
    origin: Option<HeaderValue>,
    method: Option<HeaderValue>,
) {
    h.append(header::VARY, HeaderValue::from_static("Origin"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if let Some(value) = origin {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        h.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        if let Some(verb) = method {
            h.append(
                header::VARY,
                HeaderValue::from_static(
                    "Access-Control-Request-Method, Access-Control-Request-Headers",
                ),
            );
            h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, verb);
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static(HEADERS),
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_matching_and_no_wildcard() {
        assert!(Origins::default().allow("*").is_err());
        let origins = Origins::default().allow("https://ui.example").unwrap();
        let mut h = HeaderMap::new();
        h.insert("origin", "https://ui.example".parse().unwrap());
        assert!(origins.check(&h).unwrap().is_some());
        h.append("origin", "https://ui.example".parse().unwrap());
        assert!(origins.check(&h).is_err());
        h.insert("origin", "https://ui.example.invalid".parse().unwrap());
        assert!(origins.check(&h).is_err());
    }
}
