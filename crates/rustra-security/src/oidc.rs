//! Authorization code login for a confidential client. Flow state is single-use.
use crate::{
    Error,
    authorization::Identity,
    oauth2::{Authority, endpoint},
    session,
};
use openidconnect::{
    AccessTokenHash, AuthorizationCode, ClientId, ClientSecret, CsrfToken, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient},
};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;

struct Pending {
    expires: Instant,
    state: CsrfToken,
    verifier: PkceCodeVerifier,
    nonce: Nonce,
}

pub struct Browser {
    id: ClientId,
    secret: ClientSecret,
    redirect: RedirectUrl,
    scopes: Vec<Scope>,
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
            id: ClientId::new(id),
            secret: ClientSecret::new(secret),
            redirect: RedirectUrl::new(callback).map_err(|_| Error::Config)?,
            scopes: vec![],
            pending: Mutex::new(HashMap::new()),
            exchanges: tokio::sync::Semaphore::new(16),
        })
    }
    #[must_use]
    pub fn scope(mut self, scope: &str) -> Self {
        self.scopes.push(Scope::new(scope.to_owned()));
        self
    }
    pub(crate) async fn start(&self, provider: &Authority) -> Result<(String, String), Error> {
        let client = CoreClient::from_provider_metadata(
            provider.metadata(false).await?,
            self.id.clone(),
            Some(self.secret.clone()),
        )
        .set_redirect_uri(self.redirect.clone());
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scopes(self.scopes.clone())
            .set_pkce_challenge(challenge)
            .url();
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
            || !bool::from(flow.state.secret().as_bytes().ct_eq(state.as_bytes()))
            || code.is_empty()
        {
            return Err(Error::Invalid);
        }
        let _slot = self
            .exchanges
            .try_acquire()
            .map_err(|_| Error::Unavailable)?;
        let client = CoreClient::from_provider_metadata(
            provider.metadata(true).await?,
            self.id.clone(),
            Some(self.secret.clone()),
        )
        .set_redirect_uri(self.redirect.clone());
        let response = client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|_| Error::Config)?
            .set_pkce_verifier(flow.verifier)
            .request_async(provider.client())
            .await
            .map_err(|_| Error::Invalid)?;
        let token = response.id_token().ok_or(Error::Invalid)?;
        let verifier = client.id_token_verifier();
        let claims = token
            .claims(&verifier, &flow.nonce)
            .map_err(|_| Error::Invalid)?;
        if let Some(expected) = claims.access_token_hash() {
            let hash = AccessTokenHash::from_token(
                response.access_token(),
                token.signing_alg().map_err(|_| Error::Invalid)?,
                token.signing_key(&verifier).map_err(|_| Error::Invalid)?,
            )
            .map_err(|_| Error::Invalid)?;
            if hash != *expected {
                return Err(Error::Invalid);
            }
        }
        let identity = provider.verify(response.access_token().secret()).await?;
        if identity.subject != claims.subject().as_str() {
            return Err(Error::Invalid);
        }
        Ok(identity)
    }
}
