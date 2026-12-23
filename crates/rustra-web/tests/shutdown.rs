use rustra_core::Phase;
use rustra_web::{App, Host, config::Config, routing::get};
use std::{io, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Notify, mpsc, oneshot},
    time::{Duration, timeout},
};

struct Dropped(Option<oneshot::Sender<()>>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.take().unwrap().send(()).unwrap();
    }
}

async fn exercise(force: bool) {
    let entered = Arc::new(Notify::new());
    let finish = Arc::new(Notify::new());
    let (dropped, done) = oneshot::channel();
    let dropped = Arc::new(std::sync::Mutex::new(Some(dropped)));
    let route = get({
        let entered = entered.clone();
        let finish = finish.clone();
        move || {
            let entered = entered.clone();
            let finish = finish.clone();
            let guard = Dropped(dropped.lock().unwrap().take());
            async move {
                entered.notify_one();
                finish.notified().await;
                drop(guard);
                "finished"
            }
        }
    });
    let config = Config::new()
        .args([if force {
            "--server.shutdown_ms=25"
        } else {
            "--server.shutdown_ms=3000"
        }])
        .unwrap()
        .resolve()
        .unwrap();
    let (ev, mut events) = mpsc::unbounded_channel();
    let host = Host::new(App::new().route("/", route), config)
        .observe(move |phase| ev.send(phase).unwrap());
    let state = host.context();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, rx) = oneshot::channel();
    let task = tokio::spawn(host.run_on(listener, async { rx.await.unwrap() }));
    assert_eq!(events.recv().await, Some(Phase::Starting));
    assert_eq!(events.recv().await, Some(Phase::Ready));
    assert!(state.is_ready());
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    entered.notified().await;
    stop.send(()).unwrap();
    assert_eq!(events.recv().await, Some(Phase::Stopping));
    assert!(!state.is_ready());
    if !force {
        finish.notify_one();
        let mut buf = String::new();
        socket.read_to_string(&mut buf).await.unwrap();
        assert!(buf.ends_with("finished"));
    }
    let outcome = task.await.unwrap();
    if force {
        assert_eq!(outcome.unwrap_err().kind(), io::ErrorKind::TimedOut);
    } else {
        outcome.unwrap();
    }
    done.await.unwrap();
    assert_eq!(events.recv().await, Some(Phase::Stopped));
    assert_eq!(state.phase(), Phase::Stopped);
}

#[tokio::test]
async fn drains_inflight() {
    timeout(Duration::from_secs(6), exercise(false))
        .await
        .unwrap();
}

#[tokio::test]
async fn deadline_cancels_and_joins_inflight() {
    timeout(Duration::from_secs(6), exercise(true))
        .await
        .unwrap();
}
