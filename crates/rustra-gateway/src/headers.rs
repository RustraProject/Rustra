use crate::{Access, Replay, Route};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode as Code, header};
use rustra_security::authorization::Identity;
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: &str = "idempotency-key";

fn nominated(headers: &HeaderMap, key: &str) -> bool {
    headers.get_all(header::CONNECTION).iter().any(|value| {
        value.to_str().map_or(true, |text| {
            text.split(',')
                .any(|name| name.trim().eq_ignore_ascii_case(key))
        })
    })
}

fn select(headers: &HeaderMap, names: &[&'static str]) -> HeaderMap {
    let mut selected = HeaderMap::new();
    for &name in names {
        if !nominated(headers, name) {
            for value in headers.get_all(name) {
                selected.append(name, value.clone());
            }
        }
    }
    selected
}

fn claim(text: &str) -> Result<HeaderValue, Code> {
    if text.is_empty() || text.len() > 256 || !text.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(Code::FORBIDDEN);
    }
    let mut value = HeaderValue::from_str(text).map_err(|_| Code::FORBIDDEN)?;
    value.set_sensitive(true);
    Ok(value)
}

pub(super) fn request(
    route: &Route,
    headers: &HeaderMap,
    identity: Option<&Identity>,
) -> Result<(HeaderMap, bool), Code> {
    if headers.len() > 96
        || headers
            .iter()
            .map(|(k, v)| k.as_str().len() + v.len())
            .sum::<usize>()
            > 32 * 1024
    {
        return Err(Code::REQUEST_HEADER_FIELDS_TOO_LARGE);
    }
    let mut out = select(
        headers,
        &[
            "accept",
            "accept-language",
            "content-type",
            "content-encoding",
            "if-match",
            "if-none-match",
            "if-modified-since",
        ],
    );
    if !matches!(route.access, Access::Public) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let user = identity
            .filter(|u| u.expires_at > now && !u.subject.is_empty())
            .ok_or(Code::UNAUTHORIZED)?;
        if let Access::Role(role) = &route.access
            && !user.roles.contains(role)
        {
            return Err(Code::FORBIDDEN);
        }
        out.insert("x-rustra-subject", claim(&user.subject)?);
        if let Some(tenant) = &user.tenant {
            out.insert("x-rustra-tenant", claim(tenant)?);
        }
    }
    let safe = matches!(route.method, Method::GET | Method::HEAD | Method::OPTIONS);
    let mut keyed = false;
    if route.replay == Replay::SharedIdempotency {
        let mut keys = headers.get_all(KEY).iter();
        if let Some(value) = keys.next() {
            let bytes = value.as_bytes();
            if keys.next().is_some()
                || nominated(headers, KEY)
                || !(1..=128).contains(&bytes.len())
                || !bytes
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(c))
            {
                return Err(Code::BAD_REQUEST);
            }
            let mut value = value.clone();
            value.set_sensitive(true);
            out.insert(KEY, value);
            keyed = true;
        }
    }
    Ok((out, safe || keyed))
}

pub(super) fn response(headers: &HeaderMap) -> HeaderMap {
    let mut out = select(
        headers,
        &[
            "content-type",
            "content-encoding",
            "content-language",
            "etag",
            "last-modified",
            "retry-after",
        ],
    );
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    out
}
