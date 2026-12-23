use crate::{
    Error,
    audit::{Audit, Decision, Event, Journal},
    authorization::{Identity, Params, Policy},
    cors::{self, Origins},
    now,
    oauth2::Authority,
    oidc::Browser,
    rate_limit::{Limits, Windows},
    session::{self, Store},
    single,
};
use axum::{
    Json, RequestExt, Router,
    extract::{ConnectInfo, MatchedPath, Path, Query, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rustra_error::ApiError;
use serde::Deserialize;
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const LOGIN: &str = "/auth/login";
const CALLBACK: &str = "/auth/callback";
const SESSION: &str = "/auth/session";
const LOGOUT: &str = "/auth/logout";
type ReplayKey = (String, Option<String>, Method, &'static str, String);

#[must_use]
pub struct Security {
    authority: Authority,
    policies: HashMap<Method, HashMap<&'static str, Policy>>,
    browser: Option<Browser>,
    origins: Origins,
    audit: Arc<dyn Audit>,
    limits: Limits,
    peers: Mutex<Windows<IpAddr>>,
    writes: Mutex<Windows<ReplayKey>>,
    sessions: Mutex<Store>,
}
impl Security {
    pub fn new(authority: Authority) -> Self {
        Self {
            authority,
            policies: HashMap::new(),
            browser: None,
            origins: Origins::default(),
            audit: Arc::new(Journal::default()),
            limits: Limits::default(),
            peers: Mutex::new(Windows::default()),
            writes: Mutex::new(Windows::default()),
            sessions: Mutex::new(Store::default()),
        }
    }
    pub fn browser(mut self, client: Browser) -> Self {
        self.browser = Some(client);
        self
    }
    pub fn origins(mut self, origins: Origins) -> Self {
        self.origins = origins;
        self
    }
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }
    pub fn audit(mut self, sink: Arc<dyn Audit>) -> Self {
        self.audit = sink;
        self
    }
    pub fn allow(
        mut self,
        method: Method,
        route: &'static str,
        policy: Policy,
    ) -> Result<Self, Error> {
        if !route.starts_with('/')
            || matches!(route, LOGIN | CALLBACK | LOGOUT | SESSION)
            || self
                .policies
                .entry(method)
                .or_default()
                .insert(route, policy)
                .is_some()
        {
            return Err(Error::Config);
        }
        Ok(self)
    }
    /// Apply to the complete router. Unknown operations, including management routes, stay closed.
    pub fn protect(self, mut router: Router, max_bytes: usize) -> Router {
        if self.browser.is_some() {
            router = router
                .route(LOGIN, get(reserved))
                .route(CALLBACK, get(reserved))
                .route(SESSION, get(reserved))
                .route(LOGOUT, post(reserved));
        }
        let state = Arc::new(self);
        let router = router.layer(from_fn_with_state(state.clone(), gate));
        rustra_error::protect(router, max_bytes).layer(from_fn_with_state(state, front))
    }
    fn event(&self, decision: Decision, status: StatusCode, operation: Option<&'static str>) {
        self.audit.record(Event {
            decision,
            status: status.as_u16(),
            timestamp: now(),
            operation,
        });
    }

    fn deny(&self, why: Decision, operation: Option<&'static str>) -> Response {
        let status = match why {
            Decision::Unauthenticated => StatusCode::UNAUTHORIZED,
            Decision::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Decision::Duplicate => StatusCode::CONFLICT,
            Decision::Invalid => StatusCode::BAD_REQUEST,
            Decision::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::FORBIDDEN,
        };
        self.event(why, status, operation);
        let mut res = ApiError::status(status).into_response();
        if status == StatusCode::UNAUTHORIZED {
            res.headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            res.headers_mut().insert(
                header::RETRY_AFTER,
                self.limits.window.as_secs().max(1).into(),
            );
        }
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        res
    }
    fn policy(&self, method: &Method, path: &str) -> Option<(&'static str, &Policy)> {
        self.policies
            .get(method)?
            .get_key_value(path)
            .map(|(route, p)| (*route, p))
    }

    async fn authenticate(
        &self,
        h: &axum::http::HeaderMap,
        method: &Method,
    ) -> Result<(Identity, Option<String>), Decision> {
        let credential = single(h, "authorization")?;
        let sid = session::cookie(h, session::COOKIE)?;
        match (credential, sid) {
            (Some(value), None) => {
                let (scheme, token) = value.split_once(' ').ok_or(Decision::Unauthenticated)?;
                if !scheme.eq_ignore_ascii_case("bearer") {
                    return Err(Decision::Unauthenticated);
                }
                Ok((self.authority.verify(token).await?, None))
            }
            (None, Some(id)) if self.browser.is_some() => {
                let session = self
                    .sessions
                    .lock()
                    .map_err(|_| Decision::Unavailable)?
                    .get(id)?;
                if !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
                    && (!h.contains_key(header::ORIGIN)
                        || !single(h, "x-csrf-token")
                            .map_err(|_| Decision::Csrf)?
                            .is_some_and(|s| session.matches(s)))
                {
                    return Err(Decision::Csrf);
                }
                Ok((session.identity, Some(id.to_owned())))
            }
            _ => Err(Decision::Unauthenticated),
        }
    }

    async fn authorize(
        &self,
        mut req: Request,
        next: Next,
    ) -> Result<(Response, Decision, Option<&'static str>), Decision> {
        let path = req
            .extensions()
            .get::<MatchedPath>()
            .map(|m| m.as_str())
            .unwrap_or_default();
        if let Some(browser) = &self.browser {
            if req.method() == Method::GET && path == LOGIN {
                let (url, cookie) = browser.start(&self.authority).await?;
                let res = (
                    StatusCode::SEE_OTHER,
                    [(header::LOCATION, url), (header::SET_COOKIE, cookie)],
                )
                    .into_response();
                return Ok((res, Decision::Login, Some(LOGIN)));
            }
            if req.method() == Method::GET && path == CALLBACK {
                let Query(q) = Query::<Callback>::try_from_uri(req.uri())
                    .map_err(|_| Decision::Unauthenticated)?;
                if q.iss
                    .as_deref()
                    .is_some_and(|iss| iss != self.authority.issuer())
                {
                    return Err(Decision::Unauthenticated);
                }
                let flow = session::cookie(req.headers(), session::FLOW)?
                    .ok_or(Decision::Unauthenticated)?;
                let identity = browser
                    .complete(&self.authority, flow, q.code, &q.state)
                    .await?;
                let previous = session::cookie(req.headers(), session::COOKIE)?;
                let (cookie, csrf) = self
                    .sessions
                    .lock()
                    .map_err(|_| Decision::Unavailable)?
                    .create(identity, previous)?;
                let mut response = Json(serde_json::json!({"csrf":csrf})).into_response();
                for value in [cookie, session::set_cookie(session::FLOW, "", 0)] {
                    response.headers_mut().append(
                        header::SET_COOKIE,
                        value.parse().map_err(|_| Decision::Unavailable)?,
                    );
                }
                return Ok((response, Decision::Login, Some(CALLBACK)));
            }
        }
        let (identity, session_id) = self.authenticate(req.headers(), req.method()).await?;
        if let Some(id) = session_id {
            if req.method() == Method::POST && path == LOGOUT {
                self.sessions
                    .lock()
                    .map_err(|_| Decision::Unavailable)?
                    .remove(&id);
                let cookie = session::set_cookie(session::COOKIE, "", 0);
                return Ok((
                    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response(),
                    Decision::Logout,
                    Some(LOGOUT),
                ));
            }
            if req.method() == Method::GET && path == SESSION {
                let session = self
                    .sessions
                    .lock()
                    .map_err(|_| Decision::Unavailable)?
                    .get(&id)?;
                return Ok((
                    Json(serde_json::json!({"csrf":session.csrf})).into_response(),
                    Decision::Allowed,
                    Some(SESSION),
                ));
            }
        }
        let (route, policy) = self.policy(req.method(), path).ok_or(Decision::Forbidden)?;
        let params = if route.contains('{') {
            req.extract_parts::<Path<Params>>()
                .await
                .map_err(|_| Decision::Forbidden)?
                .0
        } else {
            Params::new()
        };
        if !policy.permits(&identity, &params) {
            return Err(Decision::Forbidden);
        }
        if policy.once {
            let key = single(req.headers(), "idempotency-key")
                .map_err(|_| Decision::Invalid)?
                .filter(|s| {
                    !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_graphic())
                })
                .ok_or(Decision::Invalid)?;
            let slot = (
                identity.subject.clone(),
                identity.tenant.clone(),
                req.method().clone(),
                route,
                key.to_owned(),
            );
            if !self
                .writes
                .lock()
                .map_err(|_| Decision::Unavailable)?
                .admit(slot, 1, Duration::from_secs(300), Instant::now())
            {
                return Err(Decision::Duplicate);
            }
        }
        req.extensions_mut().insert(identity);
        Ok((next.run(req).await, Decision::Allowed, Some(route)))
    }
}

impl From<Error> for Decision {
    fn from(error: Error) -> Self {
        match error {
            Error::Invalid => Decision::Unauthenticated,
            _ => Decision::Unavailable,
        }
    }
}

#[derive(Deserialize)]
struct Callback {
    code: String,
    state: String,
    iss: Option<String>,
}
async fn reserved() -> StatusCode {
    StatusCode::FORBIDDEN
}

async fn gate(State(s): State<Arc<Security>>, req: Request, next: Next) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| s.policy(req.method(), path.as_str()).map(|r| r.0));
    match s.authorize(req, next).await {
        Ok((response, decision, operation)) => {
            s.event(decision, response.status(), operation);
            response
        }
        Err(why) => s.deny(why, route),
    }
}

async fn front(State(s): State<Arc<Security>>, req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|p| p.0.ip());
    let addr = peer.map_or(Ipv4Addr::UNSPECIFIED.into(), |ip| {
        s.limits.address(ip, req.headers())
    });
    let admitted = s.peers.lock().is_ok_and(|mut peers| {
        peers.admit(addr, s.limits.requests, s.limits.window, Instant::now())
    });
    if !admitted {
        return s.deny(Decision::RateLimited, None);
    }
    let Ok(origin) = s.origins.check(req.headers()) else {
        return s.deny(Decision::BadOrigin, None);
    };
    if req.method() == Method::OPTIONS && origin.is_some() {
        let path = req
            .extensions()
            .get::<MatchedPath>()
            .map(|m| m.as_str())
            .unwrap_or_default();
        let Some(method) = single(req.headers(), "access-control-request-method")
            .ok()
            .flatten()
            .and_then(|v| v.parse::<Method>().ok())
        else {
            return s.deny(Decision::BadOrigin, None);
        };
        let session_api = s.browser.is_some()
            && ((method == Method::POST && path == LOGOUT)
                || (method == Method::GET && path == SESSION));
        if (!session_api && s.policy(&method, path).is_none())
            || !cors::valid_headers(req.headers())
        {
            return s.deny(Decision::BadOrigin, None);
        }
        let mut res = StatusCode::NO_CONTENT.into_response();
        cors::decorate(
            res.headers_mut(),
            origin,
            Some(HeaderValue::from_str(method.as_str()).unwrap()),
        );
        s.event(Decision::Preflight, res.status(), None);
        return res;
    }
    let mut res = next.run(req).await;
    cors::decorate(res.headers_mut(), origin, None);
    res
}
