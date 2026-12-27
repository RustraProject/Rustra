//! OAuth 2.0 resource server for RS256 JWT access tokens.
use crate::{Error, authorization::Identity, now};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::Jwk};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, Semaphore};
use url::Url;

#[derive(Clone)]
pub struct Authority(Arc<Provider>);

struct Provider {
    issuer: String,
    audience: String,
    endpoint: Url,
    authorization: Url,
    token: Url,
    client: reqwest::Client,
    keys: Mutex<Cache>,
    workers: Arc<Semaphore>,
}
struct Cache {
    json: Value,
    updated: Instant,
    attempted: Option<Instant>,
}

#[derive(Deserialize, Clone)]
struct Roles {
    roles: BTreeSet<String>,
}
#[derive(Deserialize, Clone)]
struct Claims {
    sub: String,
    exp: u64,
    iat: u64,
    tenant: Option<String>,
    typ: Option<String>,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    resource_access: HashMap<String, Roles>,
}

pub(crate) fn endpoint(value: &str, local: bool) -> Result<Url, Error> {
    let url = Url::parse(value).map_err(|_| Error::Config)?;
    let secure = url.scheme() == "https";
    let loopback =
        local && url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"));
    if !(secure || loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
    {
        return Err(Error::Config);
    }
    Ok(url)
}

async fn fetch(client: &reqwest::Client, url: Url) -> Result<Value, Error> {
    let res = client
        .get(url)
        .send()
        .await
        .map_err(|_| Error::Unavailable)?;
    response_json(res).await
}

pub(crate) async fn response_json<T: serde::de::DeserializeOwned>(
    mut res: reqwest::Response,
) -> Result<T, Error> {
    if res.status() != reqwest::StatusCode::OK {
        return Err(Error::Unavailable);
    }
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| Error::Unavailable)? {
        if data.len() + chunk.len() > 512 * 1024 {
            return Err(Error::Unavailable);
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| Error::Unavailable)
}

fn find(set: &Value, kid: &str) -> Result<Option<DecodingKey>, Error> {
    let mut matches = set["keys"]
        .as_array()
        .ok_or(Error::Unavailable)?
        .iter()
        .filter(|j| j["kid"].as_str() == Some(kid));
    let Some(key) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some()
        || key["kty"] != "RSA"
        || key.get("alg").is_some_and(|v| v != "RS256")
        || key.get("use").is_some_and(|v| v != "sig")
        || key.get("key_ops").is_some_and(|v| {
            !v.as_array()
                .is_some_and(|ops| ops.iter().any(|op| op == "verify"))
        })
    {
        return Err(Error::Invalid);
    }
    let jwk: Jwk = serde_json::from_value(key.clone()).map_err(|_| Error::Invalid)?;
    DecodingKey::from_jwk(&jwk)
        .map(Some)
        .map_err(|_| Error::Invalid)
}

impl Authority {
    /// Discover a fixed HTTPS issuer. Never take the issuer from an incoming token.
    pub async fn discover(issuer: &str, audience: &str) -> Result<Self, Error> {
        Self::load(issuer, audience, false).await
    }
    /// Explicit local test exception for loopback IPs.
    pub async fn for_loopback_test(issuer: &str, audience: &str) -> Result<Self, Error> {
        Self::load(issuer, audience, true).await
    }
    async fn load(issuer: &str, audience: &str, local: bool) -> Result<Self, Error> {
        let origin = endpoint(issuer, local)?.origin();
        if audience.trim().is_empty() || issuer.ends_with('/') {
            return Err(Error::Config);
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| Error::Config)?;
        let doc = fetch(
            &client,
            endpoint(&format!("{issuer}/.well-known/openid-configuration"), local)?,
        )
        .await?;
        if doc["issuer"] != issuer {
            return Err(Error::Config);
        }
        for name in ["authorization_endpoint", "token_endpoint", "jwks_uri"] {
            if endpoint(doc[name].as_str().ok_or(Error::Config)?, local)?.origin() != origin {
                return Err(Error::Config);
            }
        }
        let url = endpoint(doc["jwks_uri"].as_str().ok_or(Error::Config)?, local)?;
        let supports = |key: &str, required: &str| {
            doc[key]
                .as_array()
                .is_some_and(|values| values.iter().any(|v| v == required))
        };
        if !supports("response_types_supported", "code")
            || !supports("id_token_signing_alg_values_supported", "RS256")
            || !doc["subject_types_supported"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        {
            return Err(Error::Config);
        }
        let authorization = endpoint(
            doc["authorization_endpoint"]
                .as_str()
                .ok_or(Error::Config)?,
            local,
        )?;
        let token = endpoint(doc["token_endpoint"].as_str().ok_or(Error::Config)?, local)?;
        let json = fetch(&client, url.clone()).await?;
        if !json["keys"].as_array().is_some_and(|v| !v.is_empty()) {
            return Err(Error::Config);
        }
        Ok(Self(Arc::new(Provider {
            issuer: issuer.into(),
            audience: audience.into(),
            endpoint: url,
            authorization,
            token,
            client,
            keys: Mutex::new(Cache {
                json,
                updated: Instant::now(),
                attempted: None,
            }),
            workers: Arc::new(Semaphore::new(16)),
        })))
    }
    pub(crate) fn client(&self) -> &reqwest::Client {
        &self.0.client
    }
    pub(crate) fn issuer(&self) -> &str {
        &self.0.issuer
    }
    pub(crate) fn audience(&self) -> &str {
        &self.0.audience
    }
    pub(crate) fn authorization_endpoint(&self) -> Url {
        self.0.authorization.clone()
    }
    pub(crate) fn token_endpoint(&self) -> Url {
        self.0.token.clone()
    }

    async fn refresh(&self, cache: &mut Cache) -> Result<(), Error> {
        if cache
            .attempted
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return if cache.updated.elapsed() >= Duration::from_secs(300) {
                Err(Error::Unavailable)
            } else {
                Ok(())
            };
        }
        cache.attempted = Some(Instant::now());
        let keys = fetch(self.client(), self.0.endpoint.clone()).await?;
        if !keys["keys"].is_array() {
            return Err(Error::Unavailable);
        }
        cache.json = keys;
        cache.updated = Instant::now();
        Ok(())
    }

    pub async fn verify(&self, token: &str) -> Result<Identity, Error> {
        let (claims, kind) = self
            .verify_signed::<Claims>(token, self.audience(), false)
            .await?;
        claims.identity(kind.as_deref(), self.audience(), now())
    }

    pub(crate) async fn verify_signed<T>(
        &self,
        token: &str,
        audience: &str,
        refresh: bool,
    ) -> Result<(T, Option<String>), Error>
    where
        T: serde::de::DeserializeOwned + Clone + Send + 'static,
    {
        if token.len() > 16384 {
            return Err(Error::Invalid);
        }
        let header = decode_header(token).map_err(|_| Error::Invalid)?;
        if header.alg != Algorithm::RS256
            || header.jku.is_some()
            || header.jwk.is_some()
            || header.x5u.is_some()
        {
            return Err(Error::Invalid);
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or(Error::Invalid)?;
        let key = {
            let mut cache = self.0.keys.lock().await;
            if refresh
                || cache.updated.elapsed() >= Duration::from_secs(300)
                || find(&cache.json, kid)?.is_none()
            {
                self.refresh(&mut cache).await?;
            }
            find(&cache.json, kid)?.ok_or(Error::Invalid)?
        };
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_required_spec_claims(&["iss", "aud", "exp", "sub"]);
        validation.set_issuer(&[self.issuer()]);
        validation.set_audience(&[audience]);
        validation.leeway = 0;
        validation.validate_nbf = true;
        let permit = self
            .0
            .workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Unavailable)?;
        let raw = token.to_owned();
        let claims = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            decode::<T>(&raw, &key, &validation)
                .map(|d| d.claims)
                .map_err(|_| Error::Invalid)
        })
        .await
        .map_err(|_| Error::Unavailable)??;
        Ok((claims, header.typ))
    }
}

impl Claims {
    fn identity(
        mut self,
        kind: Option<&str>,
        audience: &str,
        time: u64,
    ) -> Result<Identity, Error> {
        let access = match kind {
            Some("at+jwt" | "application/at+jwt") => {
                self.typ.as_deref().is_none_or(|v| v == "Bearer")
            }
            Some("JWT") | None => self.typ.as_deref() == Some("Bearer"),
            _ => false,
        };
        if !access
            || self.iat > time
            || self.exp <= time
            || self.exp <= self.iat
            || self.sub.trim().is_empty()
            || self.tenant.as_ref().is_some_and(|v| v.trim().is_empty())
        {
            return Err(Error::Invalid);
        }
        Ok(Identity {
            subject: self.sub,
            tenant: self.tenant,
            expires_at: self.exp,
            scopes: self
                .scope
                .split_ascii_whitespace()
                .map(str::to_owned)
                .collect(),
            roles: self
                .resource_access
                .remove(audience)
                .map(|r| r.roles)
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_local_ips_can_use_plain_http() {
        assert!(endpoint("http://127.0.0.1:8080", true).is_ok());
        for v in [
            "http://127.0.0.1",
            "https://guest@example.org",
            "https://example.org#fragment",
            "http://example.org",
        ] {
            assert!(endpoint(v, false).is_err());
        }
        assert!(endpoint("http://example.org", true).is_err());
    }
    #[test]
    fn require_access_token_and_current_time() {
        let c:Claims=serde_json::from_str(r#"{"sub":"a","iat":10,"exp":20,"typ":"Bearer","resource_access":{"other":{"roles":["admin"]}}}"#).unwrap();
        assert!(
            c.clone()
                .identity(Some("JWT"), "api", 15)
                .unwrap()
                .roles
                .is_empty()
        );
        assert!(c.clone().identity(Some("JWT"), "api", 9).is_err());
        assert!(c.clone().identity(Some("JWT"), "api", 20).is_err());
        let mut id = c;
        id.typ = Some("ID".into());
        assert!(id.identity(Some("JWT"), "api", 15).is_err());
    }
}
