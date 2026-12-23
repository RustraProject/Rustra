use framework::{
    observability::Telemetry,
    realtime::{Gateway, Rooms},
    security::oauth2::Authority,
};
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};
use tokio::{
    net::TcpListener,
    sync::oneshot,
    task::JoinHandle,
    time::{Duration, timeout},
};

pub const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";
pub const PARENT: &str = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
pub fn token(name: &str) -> String {
    std::env::var(format!("P14_{name}")).expect("run python -B tools/realtime.py")
}

pub struct Server {
    pub base: String,
    pub http: Client,
    pub rooms: Rooms,
    pub gateway: Gateway,
    telemetry: Telemetry,
    stop: oneshot::Sender<()>,
    task: JoinHandle<std::io::Result<()>>,
}
impl Server {
    pub async fn start() -> Self {
        let authority = Authority::for_loopback_test(&token("ISSUER"), "rustra-api")
            .await
            .unwrap();
        let telemetry = Telemetry::new("test", None).unwrap();
        let rooms = Rooms::new(["a", "b"]).unwrap();
        let gateway = Gateway::new(rooms.clone(), authority, telemetry.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (stop, rx) = oneshot::channel();
        let app = gateway.clone();
        let task = tokio::spawn(async move {
            app.serve(listener, async {
                let _ = rx.await;
            })
            .await
        });
        Self {
            base,
            http: Client::builder().no_proxy().build().unwrap(),
            rooms,
            gateway,
            telemetry,
            stop,
            task,
        }
    }
    pub fn get(&self, room: &str, user: &str) -> RequestBuilder {
        self.http
            .get(format!("{}/rooms/{room}/events", self.base))
            .bearer_auth(token(user))
            .header("traceparent", PARENT)
    }
    pub fn post(&self, room: &str, user: &str, text: &str) -> RequestBuilder {
        self.http
            .post(format!("{}/rooms/{room}/messages", self.base))
            .bearer_auth(token(user))
            .header("traceparent", PARENT)
            .json(&json!({"text":text}))
    }
    pub async fn send(&self, text: &str) -> Value {
        let res = self.post("a", "alice", text).send().await.unwrap();
        assert_eq!(res.status(), 201);
        assert_eq!(res.headers()["x-trace-id"], TRACE);
        res.json().await.unwrap()
    }
    pub async fn active(&self, n: usize) {
        timeout(Duration::from_secs(4), async {
            while self.rooms.active() != n {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected {n} subscribers, got {}", self.rooms.active()));
    }
    pub async fn finish(self) {
        self.stop.send(()).unwrap();
        timeout(Duration::from_secs(7), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(self.rooms.active(), 0);
        assert_eq!(self.gateway.tasks(), 0);
        assert!(self.telemetry.shutdown().await);
    }
}
