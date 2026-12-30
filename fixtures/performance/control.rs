//! Commands run on a separate thread. No instrumentation on timed request paths.
use std::io::{self, BufRead};
use tokio::sync::oneshot;

#[cfg(feature = "count")]
#[global_allocator]
static HEAP: &stats_alloc::StatsAlloc<std::alloc::System> = &stats_alloc::INSTRUMENTED_SYSTEM;

pub fn shutdown() -> impl Future<Output = ()> + Send + 'static {
    let (signal, closed) = oneshot::channel();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        let mut command = String::with_capacity(64);
        loop {
            command.clear();
            if !matches!(input.read_line(&mut command), Ok(n) if n > 0) {
                break;
            }
            match command.trim() {
                #[cfg(feature = "count")]
                "sample" => {
                    let stats = HEAP.stats();
                    println!(
                        "{} {} {}",
                        stats.allocations, stats.reallocations, stats.bytes_allocated
                    );
                }
                "stop" => break,
                _ => println!("unknown"),
            }
        }
        let _ = signal.send(());
    });
    async {
        let _ = closed.await;
    }
}
