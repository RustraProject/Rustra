use rustra_core::{Plugin, PluginError, Plugins, async_trait};
use std::sync::{Arc, Mutex};

type Log = Arc<Mutex<Vec<String>>>;
struct Probe(&'static str, Log, bool, &'static [&'static str]);
#[async_trait]
impl Plugin for Probe {
    fn name(&self) -> &'static str {
        self.0
    }
    fn requires(&self) -> &'static [&'static str] {
        self.3
    }
    async fn start(&mut self) -> Result<(), PluginError> {
        self.1.lock().unwrap().push(format!("start({})", self.0));
        if self.2 {
            return Err(PluginError::Start(self.0));
        }
        Ok(())
    }
    async fn stop(&mut self) {
        let op = if self.2 { "cleanup" } else { "stop" };
        self.1.lock().unwrap().push(format!("{op}({})", self.0));
    }
}

fn sequence(log: &Log, fail: bool) -> Plugins {
    Plugins::new()
        .register(Probe("A", log.clone(), false, &[]))
        .register(Probe("B", log.clone(), fail, &[]))
        .register(Probe("C", log.clone(), false, &[]))
}

#[tokio::test]
async fn partial_failure_rolls_back_once() {
    let log = Log::default();
    assert!(matches!(
        sequence(&log, true).start().await,
        Err(PluginError::Start("B"))
    ));
    assert_eq!(
        *log.lock().unwrap(),
        ["start(A)", "start(B)", "cleanup(B)", "stop(A)"]
    );
}

#[tokio::test]
async fn stops_successful_plugins_in_reverse() {
    let log = Log::default();
    sequence(&log, false).start().await.unwrap().stop().await;
    assert_eq!(
        *log.lock().unwrap(),
        [
            "start(A)", "start(B)", "start(C)", "stop(C)", "stop(B)", "stop(A)"
        ]
    );
}

#[tokio::test]
async fn graph_validated_before_start() {
    let log = Log::default();
    let make = |name, requires| Probe(name, log.clone(), false, requires);
    for plugins in [
        Plugins::new().register(make("A", &["B"])),
        Plugins::new()
            .register(make("A", &[]))
            .register(make("A", &[])),
        Plugins::new()
            .register(make("A", &["B"]))
            .register(make("B", &["A"])),
    ] {
        assert!(plugins.start().await.is_err());
        assert!(log.lock().unwrap().is_empty());
    }
    Plugins::new()
        .register(make("B", &["A"]))
        .register(make("A", &[]))
        .start()
        .await
        .unwrap()
        .stop()
        .await;
    assert_eq!(
        *log.lock().unwrap(),
        ["start(A)", "start(B)", "stop(B)", "stop(A)"]
    );
}
