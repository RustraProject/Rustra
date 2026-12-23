use crate::{
    App,
    config::Settings,
    context::{Context, Lifecycle},
    server,
};
use rustra_core::{Phase, Plugin, Plugins};
use std::{io, time::Duration};
use tokio::net::TcpListener;

/// Serve validated settings, keeping plugins alive until all HTTP tasks have joined.
#[must_use]
pub struct Host {
    app: App,
    settings: Settings,
    plugins: Plugins,
    lifecycle: Lifecycle,
    observe: Box<dyn Fn(Phase) + Send + Sync>,
}

impl Host {
    pub fn new(app: App, settings: Settings) -> Self {
        Self {
            app,
            settings,
            plugins: Plugins::new(),
            lifecycle: Lifecycle::default(),
            observe: Box::new(|_| {}),
        }
    }

    /// Install routes or middleware that need the host's read-only lifecycle and settings.
    pub fn try_map_router<E>(
        mut self,
        install: impl FnOnce(axum::Router, Context, &Settings) -> Result<axum::Router, E>,
    ) -> Result<Self, E> {
        self.app = App {
            router: install(
                self.app.into_router(),
                self.lifecycle.context(),
                &self.settings,
            )?,
        };
        Ok(self)
    }

    pub fn plugin(mut self, plugin: impl Plugin + 'static) -> Self {
        self.plugins = self.plugins.register(plugin);
        self
    }

    pub fn observe(mut self, listener: impl Fn(Phase) + Send + Sync + 'static) -> Self {
        self.observe = Box::new(listener);
        self
    }

    pub fn context(&self) -> Context {
        self.lifecycle.context()
    }

    pub async fn run(self, stop: impl Future<Output = ()>) -> io::Result<()> {
        let listener = TcpListener::bind(self.settings.server().address()).await?;
        self.run_on(listener, stop).await
    }

    pub async fn run_on(
        self,
        listener: TcpListener,
        stop: impl Future<Output = ()>,
    ) -> io::Result<()> {
        let Self {
            app,
            settings,
            plugins,
            mut lifecycle,
            observe,
        } = self;
        let mut emit = |phase| {
            lifecycle.transition(phase);
            observe(phase);
        };
        emit(Phase::Starting);
        let active = match plugins.start().await {
            Ok(active) => active,
            Err(error) => {
                drop(listener);
                emit(Phase::Stopped);
                return Err(io::Error::other(error));
            }
        };
        let grace = Duration::from_millis(settings.server().shutdown_ms);
        emit(Phase::Ready);
        let result = server::run(app.into_router(), listener, stop, grace, || {
            emit(Phase::Stopping)
        })
        .await;
        active.stop().await;
        emit(Phase::Stopped);
        result
    }
}
