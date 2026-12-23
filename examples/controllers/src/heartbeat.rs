use kit::{
    core::{Plugin, PluginError, async_trait},
    web::tokio::{self, sync::oneshot, task::JoinHandle},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

/// A background resource owned and joined by the plugin.
#[derive(Default)]
pub struct Heartbeat {
    pub ticks: Arc<AtomicU64>,
    worker: Option<(oneshot::Sender<()>, JoinHandle<()>)>,
}

#[async_trait]
impl Plugin for Heartbeat {
    fn name(&self) -> &'static str {
        "heartbeat"
    }

    async fn start(&mut self) -> Result<(), PluginError> {
        let ticks = self.ticks.clone();
        let (stop, mut done) = oneshot::channel();
        let worker = tokio::spawn(async move {
            let mut timer = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _=&mut done=>break,
                    _=timer.tick()=>{ticks.fetch_add(1,Ordering::Relaxed);}
                }
            }
        });
        self.worker = Some((stop, worker));
        Ok(())
    }

    async fn stop(&mut self) {
        if let Some((stop, worker)) = self.worker.take() {
            let _ = stop.send(());
            if let Err(e) = worker.await {
                eprintln!("Heartbeat worker failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::tokio::test]
    async fn host_joins_external_plugin() {
        let pulse = Heartbeat::default();
        let ticks = pulse.ticks.clone();
        let active = kit::core::Plugins::new()
            .register(pulse)
            .start()
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while ticks.load(Ordering::Relaxed) == 0 {
                tokio::task::yield_now().await;
            }
            active.stop().await;
        })
        .await
        .unwrap();
        assert_eq!(Arc::strong_count(&ticks), 1);
    }
}
