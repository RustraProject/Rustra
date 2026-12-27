//! Authorization code login for a confidential client. Flow state is single-use.
use crate::{
    Error,
    authorization::Identity,
    oauth2::{Authority, endpoint},
    session,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

struct Pending {
    expires: Instant,
    state: String,
    verifier: String,
    nonce: String,
}

pub struct Browser {
    id: String,
    secret: String,
    redirect: String,
    scopes: Vec<String>,
    pending: Mutex<HashMap<String, Pending>>,
    exchanges: tokio::sync::Semaphore,
}
impl Browser {
    pub fn new(id: String, secret: String, callback: String) -> Result<Self, Error> {
        Self::make(id, secret, callback, false)
    }
    pub fn for_loopback_test(id: String, secret: String, callback: String) -> Result<Self, Error> {
        Self::make(id, secret, callback, true)
    }
    fn make(id: String, secret: String, callback: String, local: bool) -> Result<Self, Error> {
        if id.trim().is_empty()
            || secret.is_empty()
            || endpoint(&callback, local)?.path() != "/auth/callback"
        {
            return Err(Error::Config);
        }
        Ok(Self {
            id,
            secret,
            redirect: callback,
            scopes: vec!["openid".to_owned()],
            pending: Mutex::new(HashMap::new()),
            exchanges: tokio::sync::Semaphore::new(16),
        })
    }
    #[must_use]
    pub fn scope(mut self, scope: &str) -> Self {
        if !self.scopes.iter().any(|s| s == scope) {
            self.scopes.push(scope.to_owned());
        }
        self
    }
    pub(crate) async fn start(&self, provider: &Authority) -> Result<(String, String), Error> {
        let verifier = session::random()?;
        let state = session::random()?;
        let nonce = session::random()?;
        let mut url = provider.authorization_endpoint();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.id)
            .append_pair("redirect_uri", &self.redirect)
            .append_pair("scope", &self.scopes.join(" "))
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        let id = session::random()?;
        let mut pending = self.pending.lock().map_err(|_| Error::Unavailable)?;
        let time = Instant::now();
        pending.retain(|_, p| p.expires > time);
        if pending.len() >= 1024 {
            return Err(Error::Unavailable);
        }
        pending.insert(
            id.clone(),
            Pending {
                expires: time + Duration::from_secs(300),
                state,
                nonce,
                verifier,
            },
        );
        Ok((
            url.to_string(),
            session::set_cookie(session::FLOW, &id, 300),
        ))
    }

    pub(crate) async fn complete(
        &self,
        provider: &Authority,
        id: &str,
        code: String,
        state: &str,
    ) -> Result<Identity, Error> {
        let flow = self
            .pending
            .lock()
            .map_err(|_| Error::Unavailable)?
            .remove(id)
            .ok_or(Error::Invalid)?;
        if flow.expires <= Instant::now()
            || !bool::from(flow.state.as_bytes().ct_eq(state.as_bytes()))
            || code.is_empty()
        {
            return Err(Error::Invalid);
        }
        let _slot = self
            .exchanges
            .try_acquire()
            .map_err(|_| Error::Unavailable)?;
        let response = provider
            .client()
            .post(provider.token_endpoint())
            .basic_auth(form_component(&self.id), Some(form_component(&self.secret)))
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("redirect_uri", self.redirect.as_str()),
                ("code_verifier", flow.verifier.as_str()),
            ])
            .send()
            .await
            .map_err(|_| Error::Unavailable)?;
        if !response.status().is_success() {
            return Err(Error::Invalid);
        }
        let tokens: Tokens = crate::oauth2::response_json(response)
            .await
            .map_err(|_| Error::Invalid)?;
        if !tokens.token_type.eq_ignore_ascii_case("bearer") {
            return Err(Error::Invalid);
        }
        let (claims, kind) = provider
            .verify_signed::<IdClaims>(&tokens.id_token, &self.id, true)
            .await?;
        if kind.as_deref().is_some_and(|t| t != "JWT") {
            return Err(Error::Invalid);
        }
        claims.validate(
            &self.id,
            &flow.nonce,
            &tokens.access_token,
            &code,
            crate::now(),
        )?;
        let identity = provider.verify(&tokens.access_token).await?;
        if identity.subject != claims.sub {
            return Err(Error::Invalid);
        }
        Ok(identity)
    }
}

// OAuth 2.0 confidential clients form-encode both Basic credentials (RFC 6749 §2.3.1).
fn form_component(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    id_token: String,
    token_type: String,
}

#[derive(Deserialize, Clone)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, Clone)]
struct IdClaims {
    aud: Audience,
    azp: Option<String>,
    sub: String,
    iat: u64,
    exp: u64,
    nonce: String,
    at_hash: Option<String>,
    c_hash: Option<String>,
}

impl IdClaims {
    // The shared RS256 verifier already checked the issuer, audience, nbf and expiry.
    // This profile trusts only this client, including for array-valued audiences.
    fn validate(
        &self,
        client: &str,
        nonce: &str,
        access: &str,
        code: &str,
        now: u64,
    ) -> Result<(), Error> {
        let client_only = match &self.aud {
            Audience::One(id) => id == client,
            Audience::Many(ids) => matches!(ids.as_slice(), [id] if id == client),
        };
        if !client_only
            || self.azp.as_deref().is_some_and(|v| v != client)
            || self.sub.trim().is_empty()
            || self.iat > now
            || self.exp <= now
            || !bool::from(self.nonce.as_bytes().ct_eq(nonce.as_bytes()))
        {
            return Err(Error::Invalid);
        }
        // OpenID Connect Core §3.1.3.6. RS256 binds the left half of the SHA-256 digest.
        for (binding, value) in [(&self.at_hash, access), (&self.c_hash, code)] {
            if let Some(expected) = binding {
                let actual = URL_SAFE_NO_PAD.encode(&Sha256::digest(value.as_bytes())[..16]);
                if !bool::from(actual.as_bytes().ct_eq(expected.as_bytes())) {
                    return Err(Error::Invalid);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn id_token_must_be_bound_to_one_client_and_the_original_flow() {
        let claims: IdClaims=serde_json::from_str(r#"{"aud":["app"],"azp":"app","nonce":"request","sub":"s","iat":10,"exp":20,"at_hash":"ungWv48Bz-pBQUDeXa4iIw"}"#).unwrap();
        let verify = |c: &IdClaims| c.validate("app", "request", "abc", "code", 15);
        assert!(verify(&claims).is_ok());
        assert!(claims.validate("app", "other", "abc", "code", 15).is_err());
        assert!(
            claims
                .validate("app", "request", "other", "code", 15)
                .is_err()
        );
        for time in [9, 20] {
            assert!(
                claims
                    .validate("app", "request", "abc", "code", time)
                    .is_err()
            );
        }
        assert!(
            verify(&IdClaims {
                azp: Some("other".into()),
                ..claims.clone()
            })
            .is_err()
        );
        assert!(
            verify(&IdClaims {
                c_hash: Some("bad".into()),
                ..claims.clone()
            })
            .is_err()
        );
        assert!(
            verify(&IdClaims {
                aud: Audience::Many(vec!["app".into(), "other".into()]),
                ..claims
            })
            .is_err()
        );
    }
}
