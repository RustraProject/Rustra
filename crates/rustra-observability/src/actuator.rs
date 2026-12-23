//! Private management routes. Constructed only with a P10 authority.
use crate::{Telemetry, health::Health};
use axum::{
    Json, Router,
    http::{Method, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use rustra_config::Settings;
use rustra_security::{Error, Security, authorization::Policy, oauth2::Authority};
use serde_json::json;
use tokio::sync::watch;

const METRICS: &str = "/manage/metrics";
const STATUS: &str = "/manage/status";
const SETTINGS: &str = "/manage/settings";
const SHUTDOWN: &str = "/manage/shutdown";

/// Explicitly opt into remote shutdown. Pass a clone into the host's stop future.
#[derive(Clone, Default)]
pub struct Shutdown(watch::Sender<bool>);
impl Shutdown {
    pub async fn wait(&self) {
        let mut rx = self.0.subscribe();
        let _ = rx.wait_for(|requested| *requested).await;
    }
}

pub fn router(
    telemetry: &Telemetry,
    health: Health,
    settings: &Settings,
    authority: Authority,
    shutdown: Option<Shutdown>,
) -> Result<Router, Error> {
    let access = Policy::authenticated()
        .scope("rustra.manage")
        .role("operator");
    let mut security = Security::new(authority)
        .allow(Method::GET, METRICS, access.clone())?
        .allow(Method::GET, STATUS, access.clone())?
        .allow(Method::GET, SETTINGS, access.clone())?;
    let registry = telemetry.metrics().clone();
    let service = telemetry.0.service.clone();
    let port = settings.server().port;
    let shutdown_ms = settings.server().shutdown_ms;
    let mut routes = Router::new()
        .route(
            METRICS,
            get(move || async move {
                match registry.render() {
                    Ok(text) => (
                        [(
                            header::CONTENT_TYPE,
                            "text/plain; version=0.0.4; charset=utf-8",
                        )],
                        text,
                    )
                        .into_response(),
                    Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                }
            }),
        )
        .route(
            STATUS,
            get(move || async move {
                let ready = health.ready().await;
                Json(json!({"phase":format!("{:?}",health.phase()).to_lowercase(),"ready":ready}))
            }),
        )
        .route(
            SETTINGS,
            get(move || async move {
                Json(json!({"service":service,"server":{"port":port,"shutdown_ms":shutdown_ms}}))
            }),
        );
    if let Some(signal) = shutdown {
        security = security.allow(Method::POST, SHUTDOWN, access.role("shutdown").once())?;
        routes = routes.route(
            SHUTDOWN,
            post(move || async move {
                signal.0.send_replace(true);
                StatusCode::ACCEPTED
            }),
        );
    }
    Ok(security.protect(routes, 1024))
}
