//! Loopback order service and a separately deployed inventory peer.
mod commands;
mod dashboard;
mod inventory;
mod projection;
mod saga;

use axum::{
    Router,
    routing::{get, post},
};
use rustra::{
    cache::Cache,
    discovery::Discovery,
    events::Retry,
    http_client::{Client, Limits},
    i18n::{Catalog, Language},
    mail::Sink,
    notification::Delivery,
    observability::Telemetry,
    outbox::{Outcome, Store},
    postgres::Database,
    web::App,
};
use serde::{Deserialize, Serialize};
use std::{env, time::Duration};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    request_id: String,
    sku: String,
    quantity: i32,
}
impl Command {
    fn valid(&self) -> bool {
        (1..=100).contains(&self.quantity)
            && [&self.request_id, &self.sku].into_iter().all(|s| {
                (1..=64).contains(&s.len())
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            })
    }
}
#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct Snapshot {
    request_id: String,
    sku: String,
    quantity: i32,
    state: String,
    revision: i32,
    trace_id: String,
}

#[derive(Clone)]
struct AppState {
    db: Database,
    events: Store,
    mail: Store,
    cache: Cache,
    obs: Telemetry,
    remote: Option<Client>,
}

async fn serve(router: Router) -> Result {
    let port = env::var("PORT")
        .unwrap_or_else(|_| "8083".into())
        .parse::<u16>()?;
    let tcp = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Listening on {}", tcp.local_addr()?);
    App::new()
        .merge(router)
        .serve_on(tcp, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

fn delivery() -> Result<Delivery> {
    let port = env::var("RUSTRA_MAIL_PORT")
        .unwrap_or_else(|_| "1025".into())
        .parse()?;
    let mut catalog = Catalog::default();
    for (key, value) in [
        ("confirmed", "Order confirmed"),
        ("cancelled", "Reservation released"),
        ("sold_out", "Out of stock"),
        ("update", "Your order status has changed."),
    ] {
        catalog.insert(Language::English, key, value);
    }
    Ok(Delivery {
        catalog,
        sink: Sink::local(port, "orders@example.test")?,
    })
}
async fn pump(app: AppState, mut smtp: Delivery, mut stop: tokio::sync::oneshot::Receiver<()>) {
    let mut view = projection::Project(app.clone());
    loop {
        if !matches!(
            stop.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ) {
            break;
        }
        let mut busy = false;
        match saga::step(&app).await {
            Ok(progress) => busy |= progress,
            Err(_) => eprintln!("Inventory step deferred. The durable lease will expire."),
        }
        let event = app.events.publish_one(&mut view).await;
        let mail = app.mail.publish_one(&mut smtp).await;
        for outcome in [event, mail] {
            match outcome {
                Ok(Outcome::Sent) => busy = true,
                Ok(Outcome::Dead) => eprintln!("Delivery moved to dead letters"),
                Err(_) => eprintln!("Outbox unavailable. Retrying."),
                _ => {}
            }
        }
        if !busy {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::main]
async fn main() -> Result {
    let mode = env::args().nth(1).unwrap_or_else(|| "serve".into());
    let db = Database::connect(&env::var("DATABASE_URL")?, Default::default()).await?;
    if mode == "inventory" {
        let interrupt = match env::args().nth(2).as_deref() {
            Some("--interrupt-reserve") => Some("reserve".into()),
            Some("--interrupt-release") => Some("release".into()),
            None => None,
            _ => return Err("unknown inventory mode".into()),
        };
        return inventory::start(db, interrupt).await;
    }
    if mode != "serve" {
        return Err("expected serve or inventory".into());
    }
    db.migrate(&sqlx::migrate!("./migrations")).await?;
    let retry = Retry::new(5, Duration::from_millis(200), Duration::from_secs(5))?;
    let events = Store::new(db.clone(), "orders", retry, 256)?;
    let mail = Store::new(db.clone(), "order_mail", retry, 256)?;
    events.install().await?;
    let remote = match env::var("INVENTORY_URL") {
        Ok(url) => {
            let mut list = tokio::time::timeout(
                Duration::from_secs(3),
                Discovery::hosts(&[&url])?.discover(),
            )
            .await??;
            if list.len() != 1 || !list[0].address().ip().is_loopback() {
                return Err("Set a single loopback inventory origin".into());
            }
            Some(Client::new(list.remove(0), Limits::new(4096, 4096)?)?)
        }
        Err(env::VarError::NotPresent) => None,
        Err(e) => return Err(e.into()),
    };
    let obs = Telemetry::new("reference-orders", None)?;
    let app = AppState {
        db,
        events,
        mail,
        cache: Cache::local("orders", 128)?,
        obs: obs.clone(),
        remote,
    };
    let mut router = Router::new()
        .route("/orders", post(commands::local))
        .route("/orders/{id}", get(projection::read))
        .route("/dashboard", get(dashboard::show))
        .route("/metrics", get(dashboard::metrics));
    if app.remote.is_some() {
        router = router.route("/sagas", post(commands::saga));
    }
    let router = obs.instrument(router.with_state(app.clone()));
    let (stop, signal) = tokio::sync::oneshot::channel();
    let mut worker = tokio::spawn(pump(app, delivery()?, signal));
    let result = serve(router).await;
    let _ = stop.send(());
    match tokio::time::timeout(Duration::from_secs(10), &mut worker).await {
        Ok(finished) => finished?,
        Err(_) => {
            worker.abort();
            let _ = worker.await;
        }
    }
    obs.shutdown().await;
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn bounded_keys_and_quantities() {
        let mut cmd = super::Command {
            request_id: "web-42".into(),
            sku: "book".into(),
            quantity: 1,
        };
        assert!(cmd.valid());
        cmd.quantity = -1;
        assert!(!cmd.valid());
        cmd.quantity = 1;
        cmd.request_id = "x".repeat(65);
        assert!(!cmd.valid());
        cmd.request_id = "../key".into();
        assert!(!cmd.valid());
    }
}
