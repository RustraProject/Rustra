//! Startup and liveness depend on the host. Readiness also checks required dependencies.
use axum::{Router, http::StatusCode, routing::get};
use rustra_context::Context;
use rustra_core::Phase;
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

type Check = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

#[must_use]
#[derive(Clone)]
pub struct Health {
    context: Context,
    checks: Vec<Check>,
    budget: Duration,
}

impl Health {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            checks: Vec::new(),
            budget: Duration::from_secs(1),
        }
    }
    pub fn require<F: Future<Output = bool> + Send + 'static>(
        mut self,
        check: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self {
        self.checks.push(Arc::new(move || Box::pin(check())));
        self
    }
    pub fn within(mut self, budget: Duration) -> Self {
        self.budget = budget;
        self
    }
    #[cfg(feature = "postgres")]
    pub fn postgres(self, database: rustra_sqlx::Database, telemetry: crate::Telemetry) -> Self {
        self.require(move || {
            let db = database.clone();
            let obs = telemetry.clone();
            async move {
                obs.sql(crate::tracing::Operation::Select, db.ready())
                    .await
                    .is_ok()
            }
        })
    }
    pub fn phase(&self) -> Phase {
        self.context.phase()
    }
    pub async fn ready(&self) -> bool {
        if !self.context.is_ready() {
            return false;
        }
        tokio::time::timeout(self.budget, async {
            for check in &self.checks {
                if !check().await {
                    return false;
                }
            }
            self.context.is_ready()
        })
        .await
        .unwrap_or(false)
    }

    /// Public probes expose only status codes. Details are under the separate actuator.
    pub fn routes(&self) -> Router {
        let live = self.context.clone();
        let startup = self.context.clone();
        let ready = self.clone();
        Router::new()
            .route(
                "/health/live",
                get(move || async move { status(live.phase() != Phase::Stopped) }),
            )
            .route(
                "/health/startup",
                get(move || async move { status(startup.is_ready()) }),
            )
            .route(
                "/health/ready",
                get(move || async move { status(ready.ready().await) }),
            )
    }
}
fn status(ok: bool) -> StatusCode {
    if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}
