//! Runtime-independent application lifecycle.
pub use async_trait::async_trait;
use std::collections::BTreeSet;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Ready,
    Stopping,
    Stopped,
}

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("Failed to start plugin {0}")]
    Start(&'static str),
    #[error("Duplicate plugin or capability {0}")]
    Conflict(&'static str),
    #[error("Plugin {0} requires unavailable capability {1}")]
    Missing(&'static str, &'static str),
    #[error("Cycle among remaining plugins: {0:?}")]
    Cycle(Vec<&'static str>),
}

/// Failure-safe startup. Stop must also release partially acquired resources.
#[async_trait]
pub trait Plugin: Send {
    fn name(&self) -> &'static str;
    fn provides(&self) -> &'static [&'static str] {
        &[]
    }
    fn requires(&self) -> &'static [&'static str] {
        &[]
    }
    async fn start(&mut self) -> Result<(), PluginError>;
    async fn stop(&mut self);
}

#[derive(Default)]
#[must_use]
pub struct Plugins(Vec<Box<dyn Plugin>>);

#[must_use = "call stop to release plugin resources"]
pub struct Running(Vec<Box<dyn Plugin>>);

impl Plugins {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(mut self, plugin: impl Plugin + 'static) -> Self {
        self.0.push(Box::new(plugin));
        self
    }

    fn ordered(mut self) -> Result<Vec<Box<dyn Plugin>>, PluginError> {
        let mut advertised = BTreeSet::new();
        for plugin in &self.0 {
            for name in std::iter::once(plugin.name()).chain(plugin.provides().iter().copied()) {
                if !advertised.insert(name) {
                    return Err(PluginError::Conflict(name));
                }
            }
        }
        for p in &self.0 {
            for &need in p.requires() {
                if !advertised.contains(need) {
                    return Err(PluginError::Missing(p.name(), need));
                }
            }
        }
        let mut available = BTreeSet::<&str>::new();
        let mut sorted = Vec::with_capacity(self.0.len());
        while !self.0.is_empty() {
            let Some(i) = self
                .0
                .iter()
                .position(|p| p.requires().iter().all(|n| available.contains(n)))
            else {
                return Err(PluginError::Cycle(
                    self.0.iter().map(|p| p.name()).collect(),
                ));
            };
            let p = self.0.remove(i);
            available.insert(p.name());
            available.extend(p.provides().iter().copied());
            sorted.push(p);
        }
        Ok(sorted)
    }

    pub async fn start(self) -> Result<Running, PluginError> {
        let mut active = Running(Vec::new());
        for mut plugin in self.ordered()? {
            if let Err(err) = plugin.start().await {
                plugin.stop().await;
                active.stop().await;
                return Err(err);
            }
            active.0.push(plugin);
        }
        Ok(active)
    }
}

impl Running {
    pub async fn stop(mut self) {
        while let Some(mut plugin) = self.0.pop() {
            plugin.stop().await;
        }
    }
}
