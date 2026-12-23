use crate::Gateway;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use std::{io, time::Duration};
use tokio::{net::TcpListener, task::JoinSet, time::timeout};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// Track HTTP/2 stream tasks as well as the sockets owned by the listener.
#[derive(Clone)]
struct Executor {
    tasks: TaskTracker,
    abort: CancellationToken,
}
impl<F> hyper::rt::Executor<F> for Executor
where
    F: Future<Output = ()> + Send + 'static,
{
    fn execute(&self, future: F) {
        let abort = self.abort.clone();
        self.tasks.spawn(async move {
            tokio::select! { _ = abort.cancelled() => {}, _ = future => {} }
        });
    }
}
impl Gateway {
    /// Serve one HTTP/1.1 + cleartext HTTP/2 listener. Terminate TLS at a trusted proxy.
    /// Shutdown seals the room service and waits for upgrades and HTTP/2 tasks.
    pub async fn serve(
        &self,
        listener: TcpListener,
        stop: impl Future<Output = ()>,
    ) -> io::Result<()> {
        let mut connections = JoinSet::new();
        let router = self.router();
        let exec = Executor {
            tasks: self.tasks.clone(),
            abort: CancellationToken::new(),
        };
        tokio::pin!(stop);
        let mut outcome = loop {
            tokio::select! {
                biased;
                _ = &mut stop => break Ok(()),
                _ = self.rooms.stopped() => break Ok(()),
                finished = connections.join_next(), if !connections.is_empty() => {
                    if let Some(Err(e)) = finished {
                        break Err(io::Error::other(e));
                    }
                }
                result = listener.accept(), if connections.len() < 1024 => {
                    let (socket, _) = match result {
                        Ok(pair) => pair,
                        Err(err) if matches!(err.kind(), io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted) => continue,
                        Err(err) => break Err(err),
                    };
                    let service = TowerToHyperService::new(router.clone());
                    let rooms = self.rooms.clone();
                    let mut builder = Builder::new(exec.clone());
                    builder.http1().timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(15));
                    builder.http2().max_concurrent_streams(128);
                    connections.spawn(async move {
                        let conn = builder.serve_connection_with_upgrades(TokioIo::new(socket), service);
                        tokio::pin!(conn);
                        tokio::select! {
                            _ = rooms.stopped() => {
                                conn.as_mut().graceful_shutdown();
                                let _ = conn.await;
                            }
                            _ = &mut conn => {}
                        }
                    });
                }
            }
        };
        drop(listener);
        self.rooms.shutdown();
        let drain = async {
            while let Some(joined) = connections.join_next().await {
                if let Err(e) = joined {
                    outcome = Err(io::Error::other(e));
                }
            }
            self.tasks.close();
            self.tasks.wait().await;
        };
        if timeout(Duration::from_secs(5), drain).await.is_err() {
            exec.abort.cancel();
            connections.shutdown().await;
            self.tasks.close();
            self.tasks.wait().await;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "protocol drain deadline exceeded",
            ));
        }
        outcome
    }
}
