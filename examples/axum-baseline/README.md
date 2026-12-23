# Plaintext baseline

Run `cargo run --locked --release -p axum-baseline -- 127.0.0.1:8080`. Use the same command with `-p hello` after stopping the first process. Both serve an empty GET request at `/hello` with status 200, UTF-8 text/plain and the exact bytes `Hello, Rustra!` without a newline. No database or application middleware is involved.

Check parity with `cargo test -p hello --test http`. For performance trials use the same release profile, worker count, logging, client, keep-alive settings, hardware and offered load. Warm up before each run, save raw samples and error counts for at least five independent pairs. Compute the median of per-run p99 values at equal sustainable load. This fixture establishes behavior. It makes no performance claim.
