//! Soak target. Control data uses stdin and stdout outside the HTTP workload.
use rustra::prelude::*;
use std::io::{self, BufRead};
use tokio::sync::{mpsc, oneshot};

const CAPACITY: usize = 32;

#[tokio::main(worker_threads = 2)]
async fn main() -> io::Result<()> {
    let (queue, mut jobs) = mpsc::channel::<oneshot::Sender<()>>(CAPACITY);
    let worker = tokio::spawn(async move {
        while let Some(done) = jobs.recv().await {
            let _ = done.send(());
        }
    });
    let runtime = tokio::runtime::Handle::current();
    let (stop, closed) = oneshot::channel();
    let sender = queue.clone();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if line != "sample" {
                break;
            }
            println!(
                "{} {}",
                runtime.metrics().num_alive_tasks(),
                CAPACITY - sender.capacity()
            );
        }
        drop(sender);
        let _ = stop.send(());
    });
    let app = App::new().route(
        "/work",
        get(move || {
            let tx = queue.clone();
            async move {
                let (done, wait) = oneshot::channel();
                if tx.try_send(done).is_ok() && wait.await.is_ok() {
                    "done"
                } else {
                    "rejected"
                }
            }
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    println!("Listening on {}", socket.local_addr()?);
    app.serve_until(
        socket,
        async {
            let _ = closed.await;
        },
        std::time::Duration::from_secs(5),
    )
    .await?;
    worker.await.map_err(io::Error::other)?;
    Ok(())
}
