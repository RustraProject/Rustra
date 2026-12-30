//! Explicit HTTP routes over a bounded pool of discovered, health-checked peers.
mod forward;
mod headers;
use axum::{
    Router,
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::any,
};
use rustra_discovery::{Discovery, Endpoint};
pub use rustra_http_client::CancellationToken;
use rustra_http_client::{Client, Limits};
use rustra_observability::Telemetry;
use rustra_resilience::{Budget, Bulkhead, Circuit, State, Trial};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::Mutex,
    task::JoinSet,
    time::{Instant, timeout},
};

#[derive(Clone, Debug)]
pub enum Access {
    Public,
    /// Requires a live P10 Identity in request extensions.
    Authenticated,
    Role(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replay {
    /// Only GET, HEAD and OPTIONS can be retried.
    SafeOnly,
    /// All peers must enforce the same durable key and payload contract.
    SharedIdempotency,
}

#[derive(Clone, Debug)]
pub struct Route {
    pub method: Method,
    pub path: String,
    pub upstream_path: String,
    pub access: Access,
    pub replay: Replay,
}

pub struct Config {
    pub discovery: Discovery,
    pub health_path: String,
    pub routes: Vec<Route>,
    pub limits: Limits,
    pub budget: Budget,
    pub active: usize,
    pub waiting: usize,
    pub failure_threshold: u32,
    pub cooldown: Duration,
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    #[error("invalid gateway configuration")]
    Config,
    #[error("service discovery failed")]
    Discovery,
    #[error("refresh already in progress")]
    RefreshBusy,
}

#[derive(Clone, Debug)]
pub struct PeerStatus {
    pub endpoint: Endpoint,
    pub healthy: bool,
    pub circuit: State,
}

struct Peer {
    client: Client,
    healthy: AtomicBool,
    circuit: Circuit,
}

struct Inner {
    config: Config,
    routes: HashMap<String, HashMap<Method, usize>>,
    telemetry: Telemetry,
    gate: Bulkhead,
    peers: RwLock<Vec<Arc<Peer>>>,
    refreshing: Mutex<()>,
    cursor: AtomicUsize,
}

#[derive(Clone)]
pub struct Gateway(Arc<Inner>);

fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 1024
        && !path.contains("//")
        && path.split('/').all(|segment| {
            !matches!(segment, "." | "..")
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-~".contains(&c))
        })
}

impl Gateway {
    pub async fn new(config: Config, telemetry: Telemetry) -> Result<Self, Error> {
        if !(1..=1024).contains(&config.routes.len()) || !valid_path(&config.health_path) {
            return Err(Error::Config);
        }
        let mut routes = HashMap::<String, HashMap<Method, usize>>::new();
        for (index, r) in config.routes.iter().enumerate() {
            if !valid_path(&r.path)
                || !valid_path(&r.upstream_path)
                || !matches!(
                    r.method,
                    Method::GET
                        | Method::HEAD
                        | Method::OPTIONS
                        | Method::POST
                        | Method::PUT
                        | Method::PATCH
                        | Method::DELETE
                )
                || matches!(&r.access,Access::Role(role) if role.trim().is_empty()||role.len()>128)
                || routes
                    .entry(r.path.clone())
                    .or_default()
                    .insert(r.method.clone(), index)
                    .is_some()
            {
                return Err(Error::Config);
            }
        }
        let gate = Bulkhead::new(config.active, config.waiting).map_err(|_| Error::Config)?;
        Circuit::new(config.failure_threshold, config.cooldown).map_err(|_| Error::Config)?;
        let gateway = Self(Arc::new(Inner {
            config,
            routes,
            telemetry,
            gate,
            peers: RwLock::new(Vec::new()),
            refreshing: Mutex::new(()),
            cursor: AtomicUsize::new(0),
        }));
        gateway.refresh().await?;
        Ok(gateway)
    }

    /// Apply P10 security middleware to this router for protected routes.
    /// Apply Telemetry::instrument outside it for inbound trace context.
    pub fn router(&self) -> Router {
        let mut router = Router::new();
        for path in self.0.routes.keys() {
            let gateway = self.clone();
            router = router.route(
                path,
                any(move |request: Request| {
                    let gateway = gateway.clone();
                    async move { gateway.dispatch(request).await }
                }),
            );
        }
        router
    }
    pub fn active(&self) -> usize {
        self.0.gate.active()
    }
    pub fn waiting(&self) -> usize {
        self.0.gate.waiting()
    }
    pub fn status(&self) -> Vec<PeerStatus> {
        self.0
            .peers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|p| PeerStatus {
                endpoint: p.client.endpoint().clone(),
                healthy: p.healthy.load(Ordering::Acquire),
                circuit: p.circuit.state(),
            })
            .collect()
    }
    pub fn ready(&self) -> bool {
        self.status()
            .iter()
            .any(|s| s.healthy && s.circuit != State::Open)
    }
    fn select(&self, offset: &mut Option<usize>) -> Option<(Arc<Peer>, Trial)> {
        let peers = self.0.peers.read().unwrap_or_else(|e| e.into_inner());
        let mut next = if let Some(index) = *offset {
            index
        } else {
            // Rotate across eligible peers, not across failed DNS answers.
            let eligible = |p: &&Arc<Peer>| {
                p.healthy.load(Ordering::Acquire) && p.circuit.state() != State::Open
            };
            let count = peers.iter().filter(eligible).count();
            if count == 0 {
                return None;
            }
            let turn = self.0.cursor.fetch_add(1, Ordering::Relaxed) % count;
            peers
                .iter()
                .enumerate()
                .filter(|(_, peer)| eligible(peer))
                .nth(turn)
                .map_or(0, |(index, _)| index)
        };
        for _ in 0..peers.len() {
            let peer = &peers[next % peers.len()];
            next = next.wrapping_add(1);
            *offset = Some(next);
            if peer.healthy.load(Ordering::Acquire)
                && let Some(trial) = peer.circuit.admit()
            {
                return Some((peer.clone(), trial));
            }
        }
        None
    }

    /// Probe a complete candidate set before swapping membership. Retained
    /// endpoints keep their circuit and client even across DNS refreshes.
    pub async fn refresh(&self) -> Result<(), Error> {
        let _guard = self
            .0
            .refreshing
            .try_lock()
            .map_err(|_| Error::RefreshBusy)?;
        let cfg = &self.0.config;
        let endpoints = timeout(cfg.budget.total(), cfg.discovery.discover())
            .await
            .map_err(|_| Error::Discovery)?
            .map_err(|_| Error::Discovery)?;
        let existing = self
            .0
            .peers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut peers = Vec::with_capacity(endpoints.len());
        let mut checks = JoinSet::new();
        for endpoint in endpoints {
            let peer = if let Some(peer) = existing
                .iter()
                .find(|peer| peer.client.endpoint() == &endpoint)
            {
                peer.clone()
            } else {
                Arc::new(Peer {
                    client: Client::new(endpoint, cfg.limits)
                        .map_err(|_| Error::Config)?
                        .observed(self.0.telemetry.clone()),
                    healthy: AtomicBool::new(false),
                    circuit: Circuit::new(cfg.failure_threshold, cfg.cooldown)
                        .map_err(|_| Error::Config)?,
                })
            };
            let request = axum::http::Request::get(&cfg.health_path)
                .body(axum::body::Bytes::new())
                .map_err(|_| Error::Config)?;
            let client = peer.client.clone();
            let end = Instant::now() + cfg.budget.attempt();
            let index = peers.len();
            checks.spawn(async move {
                let result = client.send(request, end, &CancellationToken::new()).await;
                (index, result.is_ok_and(|r| r.status().is_success()))
            });
            peers.push(peer);
        }
        let mut healthy = HashSet::new();
        while let Some(check) = checks.join_next().await {
            let (index, ok) = check.map_err(|_| Error::Discovery)?;
            if ok {
                healthy.insert(index);
            }
        }
        let mut current = self.0.peers.write().unwrap_or_else(|e| e.into_inner());
        for (index, peer) in peers.iter().enumerate() {
            peer.healthy
                .store(healthy.contains(&index), Ordering::Release);
        }
        *current = peers;
        Ok(())
    }

    /// Single periodic refresh loop with no catch-up burst. The application
    /// owns this future and cancels it during shutdown.
    pub async fn maintain(&self, period: Duration, stop: CancellationToken) -> Result<(), Error> {
        if !(Duration::from_millis(100)..=Duration::from_secs(3600)).contains(&period) {
            return Err(Error::Config);
        }
        loop {
            tokio::select! {
                biased;
                _=stop.cancelled()=>return Ok(()),
                result=async{tokio::time::sleep(period).await;self.refresh().await}=>{
                    if let Err(reason)=result{tracing::warn!(%reason,"gateway refresh skipped");}
                }
            }
        }
    }

    async fn dispatch(&self, request: Request) -> Response {
        let Some(routes) = self.0.routes.get(request.uri().path()) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let Some(&index) = routes.get(request.method()) else {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        };
        let route = &self.0.config.routes[index];
        let deadline = self.0.config.budget.start();
        let cancel = request
            .extensions()
            .get::<CancellationToken>()
            .cloned()
            .unwrap_or_default();
        tokio::select! {
            biased;
            _=cancel.cancelled()=>StatusCode::REQUEST_TIMEOUT.into_response(),
            result=tokio::time::timeout_at(deadline.end(),self.forward(request,route,deadline,&cancel))=>{
                match result{
                    Ok(Ok(response))=>response,
                    Ok(Err(code))=>code.into_response(),
                    Err(_)=>StatusCode::GATEWAY_TIMEOUT.into_response(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_route_paths() {
        for value in [
            "//other",
            "/a/../b",
            "/a%2fb",
            "http://other",
            "/a?target=b",
            "/{id}",
            "/a#x",
        ] {
            assert!(!super::valid_path(value));
        }
        assert!(super::valid_path("/v1/items-10"));
    }
}
