use axum::{
    Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use rustra::{
    discovery::Discovery,
    gateway::{Access, CancellationToken, Config, Gateway, Replay, Route},
    http_client::Limits,
    observability::Telemetry,
    resilience::Budget,
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle, time::timeout};

pub const SECOND: Duration = Duration::from_secs(1);
pub struct Server {
    pub addr: SocketAddr,
    token: CancellationToken,
    task: Option<JoinHandle<()>>,
}
impl Server {
    async fn serve(listener: TcpListener, app: Router) -> Self {
        let addr = listener.local_addr().unwrap();
        let token = CancellationToken::new();
        let stop = token.clone();
        let task = tokio::spawn(async move {
            rustra::web::App::new()
                .merge(app)
                .serve_on(listener, stop.cancelled_owned())
                .await
                .unwrap();
        });
        Self {
            addr,
            token,
            task: Some(task),
        }
    }
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
    pub async fn stop(mut self) {
        self.token.cancel();
        timeout(3 * SECOND, self.task.take().unwrap())
            .await
            .unwrap()
            .unwrap();
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[derive(Clone, Copy)]
pub enum Mode {
    Normal,
    Fail,
    RetryLater,
    Slow,
    Redirect,
    Oversize,
}
#[derive(Clone)]
pub struct Seen {
    pub headers: HeaderMap,
    pub target: String,
    pub bytes: Bytes,
}
#[derive(Default)]
pub struct Effects {
    pub plain: AtomicUsize,
    pub keyed: Mutex<HashMap<String, Bytes>>,
}
pub struct Service {
    name: &'static str,
    mode: Mutex<Mode>,
    ready: AtomicBool,
    pub calls: Mutex<Vec<Seen>>,
    pub effects: Arc<Effects>,
}
impl Service {
    pub fn new(name: &'static str) -> Arc<Self> {
        Self::shared(name, Arc::default())
    }
    pub fn shared(name: &'static str, effects: Arc<Effects>) -> Arc<Self> {
        Arc::new(Self {
            name,
            effects,
            mode: Mutex::new(Mode::Normal),
            ready: AtomicBool::new(true),
            calls: Mutex::default(),
        })
    }
    pub fn mode(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }
    pub fn ready(&self, value: bool) {
        self.ready.store(value, Ordering::SeqCst);
    }
    pub fn hits(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
    pub async fn start(self: &Arc<Self>, port: u16) -> Server {
        let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let app = Router::new()
            .route(
                "/health",
                get(|State(s): State<Arc<Service>>| async move {
                    if s.ready.load(Ordering::SeqCst) {
                        StatusCode::OK
                    } else {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                }),
            )
            .route("/internal", any(call))
            .with_state(self.clone());
        Server::serve(listener, app).await
    }
}
async fn call(
    State(service): State<Arc<Service>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    service.calls.lock().unwrap().push(Seen {
        headers: headers.clone(),
        target: uri.to_string(),
        bytes: bytes.clone(),
    });
    // Deliberately commit before returning 503 to exercise ambiguous acknowledgements.
    if method == Method::POST {
        if let Some(key) = headers.get("idempotency-key") {
            let mut effects = service.effects.keyed.lock().unwrap();
            let previous = effects
                .entry(key.to_str().unwrap().into())
                .or_insert_with(|| bytes.clone());
            if previous != &bytes {
                return StatusCode::CONFLICT.into_response();
            }
        } else {
            service.effects.plain.fetch_add(1, Ordering::SeqCst);
        }
    }
    let mode = *service.mode.lock().unwrap();
    match mode {
        Mode::Fail => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Mode::RetryLater => {
            return (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "30")]).into_response();
        }
        Mode::Slow => tokio::time::sleep(3 * SECOND).await,
        Mode::Redirect => return (StatusCode::FOUND, [("location", "/internal")]).into_response(),
        Mode::Oversize => return "z".repeat(4096).into_response(),
        Mode::Normal => {}
    }
    (
        [
            ("set-cookie", "private=value"),
            ("x-debug", "private"),
            ("etag", "v1"),
        ],
        service.name,
    )
        .into_response()
}

pub fn settings(servers: &[&Server]) -> Config {
    let origins = servers.iter().map(|s| s.url("")).collect::<Vec<_>>();
    let origins = origins.iter().map(String::as_str).collect::<Vec<_>>();
    let route = |method, path: &str, access, replay| Route {
        method,
        path: path.into(),
        upstream_path: "/internal".into(),
        access,
        replay,
    };
    Config {
        discovery: Discovery::hosts(&origins).unwrap(),
        routes: vec![
            route(Method::GET, "/read", Access::Public, Replay::SafeOnly),
            route(Method::POST, "/write", Access::Public, Replay::SafeOnly),
            route(
                Method::POST,
                "/orders",
                Access::Public,
                Replay::SharedIdempotency,
            ),
            route(
                Method::GET,
                "/private",
                Access::Role("member".into()),
                Replay::SafeOnly,
            ),
        ],
        health_path: "/health".into(),
        limits: Limits::new(1024, 1024).unwrap(),
        budget: Budget::new(4 * SECOND, SECOND, 2, Duration::from_millis(5)).unwrap(),
        active: 8,
        waiting: 8,
        failure_threshold: 2,
        cooldown: Duration::from_millis(300),
    }
}
pub async fn start(config: Config) -> (Gateway, Server, Telemetry) {
    let obs = Telemetry::new("edge", None).unwrap();
    let gateway = Gateway::new(config, obs.clone()).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let edge = Server::serve(listener, obs.instrument(gateway.router())).await;
    (gateway, edge, obs)
}
pub fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(8 * SECOND)
        .build()
        .unwrap()
}
pub async fn wait_until(test: impl Fn() -> bool) {
    timeout(3 * SECOND, async {
        while !test() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
