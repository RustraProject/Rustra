use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{io, net::SocketAddr, time::Duration};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
    time::timeout,
};

const CONNECTION_LIMIT: usize = 1024;

async fn connection(
    mut stream: TcpStream,
    peer: SocketAddr,
    router: Router,
    mut stop: watch::Receiver<()>,
) {
    // Do not hold small streaming frames behind a delayed ACK. A socket
    // option failure must not discard an otherwise usable connection.
    let _ = stream.set_nodelay(true);
    // Router<()> is always ready. Dispatch directly, keeping the peer in
    // request extensions even when different routes share this connection.
    let router = std::cell::RefCell::new(router);
    let service = hyper::service::service_fn(move |mut request| {
        request
            .extensions_mut()
            .insert(axum::extract::ConnectInfo(peer));
        tower::Service::call(&mut *router.borrow_mut(), request)
    });
    {
        let response = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(Duration::from_secs(15))
            .serve_connection(TokioIo::new(&mut stream), service);
        tokio::pin!(response);
        // Peer disconnects and malformed requests are local to this connection.
        tokio::select! {
            biased;
            _ = stop.changed() => {
                response.as_mut().graceful_shutdown();
                let _ = response.await;
                return;
            }
            result = &mut response => if result.is_err() { return; }
        }
    }

    // Hyper has closed the write half. Discard a bounded amount of in-flight data
    // so an unread POST body cannot reset a just-sent 401, 403 or 405 response.
    let mut pending = stream.take(64 * 1024);
    let mut sink = tokio::io::sink();
    tokio::select! {
        _ = stop.changed() => {}
        _ = timeout(Duration::from_millis(50), tokio::io::copy(&mut pending, &mut sink)) => {}
    }
}

pub(super) async fn run(
    router: Router,
    listener: TcpListener,
    stop: impl Future<Output = ()>,
    grace: Duration,
    on_stopping: impl FnOnce(),
) -> io::Result<()> {
    // Materialize handler services once, before cloning the router for connections.
    let router = router.with_state(());
    let (closing, _) = watch::channel(());
    let mut connections = JoinSet::new();
    tokio::pin!(stop);
    let result = loop {
        tokio::select! {
            biased;
            _ = &mut stop => break Ok(()),
            finished = connections.join_next(), if !connections.is_empty() => {
                if let Some(Err(e)) = finished {break Err(io::Error::other(e));}
            }
            accepted = listener.accept(), if connections.len() < CONNECTION_LIMIT => {
                match accepted {
                    Ok((socket, peer)) => {
                        connections.spawn(connection(socket, peer, router.clone(), closing.subscribe()));
                    }
                    Err(e) if matches!(e.kind(),io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted) => continue,
                    Err(e) => break Err(e),
                }
            }
        }
    };
    drop(listener);
    on_stopping();
    drop(closing);
    let drain = async {
        let mut outcome = result;
        while let Some(joined) = connections.join_next().await {
            if let Err(e) = joined {
                outcome = Err(io::Error::other(e));
            }
        }
        outcome
    };
    match timeout(grace, drain).await {
        Ok(outcome) => outcome,
        Err(_) => {
            connections.shutdown().await;
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "HTTP drain deadline exceeded",
            ))
        }
    }
}
