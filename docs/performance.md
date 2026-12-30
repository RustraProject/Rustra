# Performance and stability

The [measurement design](adr/0016-measurements.md) fixes the acceptance rules. Keep [raw evidence](evidence/P18.md) alongside the code under test. Run on a dedicated local machine with adequate free space in the system temporary directory. The clients only connect to loopback. The SQL tests start a disposable PostgreSQL 17.12 container and never use the caller's database. Docker, Git, Rust 1.94.1 or later, and Python 3.11 or later are required. The Windows reference used Python 3.14 and stable Rust for release measurements.

## Run

From the repository root install the [driver dependencies](../tools/perf-requirements.txt) in a virtual environment. For Windows use `.venv\Scripts\python.exe` in place of `.venv/bin/python`. Keep the same Rust toolchain, power mode and Cargo output root throughout. Allow registry access on the initial build. Leave `CARGO_TARGET_DIR` unset for the default output or set it to an absolute directory. Records go to `target/p18` by default. Set `RUSTRA_PERF_OUT` to an independent output directory for a new series. Archive records before repeating a command with the same name.

```sh
python -m venv .venv
.venv/bin/python -m pip install -r tools/perf-requirements.txt
rustup component add llvm-tools-preview
cargo test --locked --manifest-path fixtures/performance/Cargo.toml --workspace --all-targets --all-features
.venv/bin/python -B tools/perf_test.py
.venv/bin/python -B tools/perf_coverage.py
cargo build --locked --release --manifest-path fixtures/performance/Cargo.toml -p soak
.venv/bin/python -B tools/perf_build.py
.venv/bin/python -B tools/perf_run.py --check
.venv/bin/python -B tools/perf_soak.py smoke
```

The check mode exercises the real protocols for one shortened trial. The [CI job](../.github/workflows/verify.yml) runs it to catch integration errors. It cannot provide comparative or long-term evidence. For the complete set run the following separately from other CPU-heavy work. A custom duration writes a separate file and cannot stand in for either profile.

```sh
.venv/bin/python -B tools/perf_build.py --timings
.venv/bin/python -B tools/perf_run.py
.venv/bin/python -B tools/perf_soak.py long
.venv/bin/python -B tools/perf_report.py
```

For an interrupted full run, keep the same source, inputs and binaries. Run `tools/perf_run.py --resume` to verify the environment and repeat the preflight on a new database. The runner appends unfinished measurements and records a separate recheck of a failed window. The original measurements remain in the five-trial totals. A `completed_with_failures` record still requires investigation. Inspect the error type and SQL counts before interpreting a client timeout.

Use `--case hello` or another case name on the runner to investigate one row. If the 200/s plaintext schedule proves unstable, use `tools/perf_run.py --steady` after all other workloads finish. This additional five-trial series sends 50 requests/s for 20 seconds with the same warm-up and clients. The reporter shows this separately and retains the original results. The reporter expects the complete default files. Pass a directory as its argument to recompute the report from an archived set. An incomplete set cannot produce a complete table. Read all target decisions before considering release readiness.

## What runs

The [builder](../tools/perf_build.py) builds distinct packages for the [plaintext comparison](../fixtures/performance/plain/src/main.rs), [service workloads](../fixtures/performance/api/src/main.rs), [driver](../fixtures/performance/driver/src/main.rs) and [static graph](../fixtures/performance/injection/src/main.rs). The primary raw targets do not enable Rustra. The production library has no benchmark-only hooks. Each short trial receives a fresh process, an ephemeral port, two Tokio workers, no request logs and the same fixed input. The [runner](../tools/perf_run.py) verifies the HTTP contract, both valid and invalid examples, WebSocket messages and database effects before timing. A mismatch fails the run. The two concurrency levels are one and four persistent connections.

| Case | Request and checks | Aggregate rate/s | Measured seconds |
| --- | --- | ---: | ---: |
| hello | P00 and P01 GET /hello with identical bytes and media type | 200 | 10 |
| json | One JSON record with name and email, required nonblank name and contact validation, same serialized response | 160 | 8 |
| auth | A preverified fixture identity, writer role, records scope, tenant demo. Three allowed to one denied. Missing identity and wrong tenant checked separately | 160 | 8 |
| read | One bound lookup of a seeded product | 48 | 21 |
| write | One inserted note with its contents checked | 24 | 42 |
| tx | Insert order, decrement stock and insert linked outbox row, three commits per explicit rollback | 24 | 42 |
| ws | A 64-byte text message and one recipient per client, 8 queued items, 64 retained messages | 80 | 15 |

SQL workloads use the [same schema](../tools/perf_run.py), an eight-connection pool, five-second acquisition, 15-second statement and 30-second transaction timeouts, disabled statement logging and read committed transactions. Each starts from one million units. Reset the database before warm-up and again before measurement. Check notes, purchases, inventory and outbox contents after both. The third SQL target hosts the actual P05 users router with a protected database route group. It calls SQLx directly. The Rustra target uses the P06 pool and P07 transaction wrapper. The outbox cost includes the local SQL insert only. No broker publishes in this measurement.

The authorization control is a fixed decision table for the two test identities. The Rustra side evaluates P10 Policy. Neither calls a token issuer. The [socket comparison](../fixtures/performance/api/src/socket.rs) uses an upgrade-capable Axum listener on both sides. A bounded Tokio channel and history provide the raw control. Rustra uses P14 Rooms, subscription, access checks and event delivery. Each socket is its own room to avoid changing fanout with concurrency. The full Gateway's bearer authentication, heartbeat and acknowledgement protocol are outside the comparison.

## Isolated experiments

Run `tools/perf_build.py --timings --include-web` for five clean and edited builds of each of the raw, HTTP-only and full web targets. The full web control switches only the feature name in the temporary hello manifest. The entry point, handler, edit, Rust toolchain, jobs, release profile and lockfile stay the same. Plain `--timings` measures the checkout without the third target. For the historical TOML experiment, use `tools/perf_build.py --timings --toml default` and `--toml parse`. Both TOML experiments select the full web control so the parser is exercised. The TOML variants resolve the lock offline before timing. Use `cargo fetch --locked --manifest-path fixtures/performance/Cargo.toml` once first for all supported targets.

Run `tools/perf_variant.py` after the release builder to compare Hyper's [write strategy](https://docs.rs/hyper/latest/hyper/server/conn/http1/struct.Builder.html#method.writev). Only a disposable source copy forces coalescing. A preflight checks the success and missing routes, then five trials rotate the raw, standard and coalesced implementations. Use `tools/perf_variant.py --latency` to compare the same three variants with four clients and 50 scheduled requests/s. The output is separate from the primary measurements. Repeat on the same host without concurrent compiles.

For the [HTTP follow-up](adr/0017-http.md), keep both release binaries `plain-framework` and `plain-framework-count` from the previous build in a separate directory before rebuilding. Preserve the executable suffix on Windows. The following commands assume the standard release build and the `soak` package above have completed.

```sh
.venv/bin/python -B tools/perf_variant.py --previous target/p1807/before
.venv/bin/python -B tools/perf_bodies.py
.venv/bin/python -B tools/perf_build.py --timings --include-web
```

The previous-binary option is for local archives built from trusted source with the same toolchain. Omit it for a three-way comparison without the old executable. `perf_bodies.py` builds the same temporary transport variant for both plaintext and larger responses. Use `--reuse` on either comparison only when matching variant binaries are already present. The [large-body diagnostic](../fixtures/performance/src/bin/bodies.rs) uses a common binary for the Axum listener and Rustra server so both use the same routes. A separate binary forces coalescing in Rustra. Each trial uses one or four persistent clients, one second of warm-up and a three-second measurement. Each client checks all bytes, status and framing on both a fixed 1 MiB response and 64 streamed 16 KiB blocks. The MiB/s figure includes client overhead. It is a diagnostic without an independent release threshold. A [loopback regression](../crates/rustra-web/tests/transfer.rs) also checks progressive delivery with a deliberately stalled upload.

For a separate estimate of machine variability, run `tools/perf_interleave.py` after `perf_variant.py --previous`. The [control experiment](../tools/perf_interleave.py) starts two processes using the exact same raw executable, one previous Rustra process and one new Rustra process per trial and concurrency. The driver visits one process at a time. Eight balanced rounds per trial rotate all positions and use the same Rust client, one second of warm-up and one second of throughput per visit. Average the eight measured blocks within each trial, then summarize the five trials. Flag a trial when the two Axum rates differ by more than 5% of the first control. Retain all trials. This measures timing sensitivity independently of the primary five-second throughput test.

Run `tools/perf_interleave.py --latency` for the four-client 50/s diagnostic with the same two identical Axum controls. Each process receives the original two-second warm-up and twenty seconds of measured traffic. Compute post-dispatch duration per request by subtracting that request's dispatch delay from its total time, then take the nearest-rank p99. This interval includes client processing and networking. Comparing percentiles of separate components is diagnostic only. The original scheduled p99 remains the acceptance metric.

## HTTP and PostgreSQL lab

The [completed rerun](evidence/P18.08b.md) uses the [updated controls](adr/0019-dispatch-and-reservation.md). To reproduce the tables from the full archive, use `.venv/bin/python -B tools/perf_lab_report.py docs/evidence/P18.08b`. Keep the older partial archive separate. It uses different SQL statements and control binaries.

The [P18.08 launcher](../tools/perf_lab_host.py) expects Linux x86-64 containers, a Docker engine with cgroup v2, logical CPUs 0 through 11 and memory for a 9 GiB build container and a 2 GiB database. Install the same host Python dependencies as above. Reserve the host for the run, including its storage. The launcher asks for new output paths and leaves the checkout unchanged. Allow several hours for a full run, including two uninterrupted hours of stability testing.

```sh
.venv/bin/python -B tools/perf_lab_host.py target/p1808/rehearsal --check
.venv/bin/python -B tools/perf_lab_host.py target/p1808/rebuild
.venv/bin/python -B tools/perf_lab_report.py target/p1808/rebuild
```

The rehearsal builds the release targets, validates the protocol and exercises all 34 combinations at reduced duration. The default report requires a complete run. To inspect the time-limited archived experiment, run `.venv/bin/python -B tools/perf_lab_report.py docs/evidence/P18.08 --partial`. This mode checks four complete rounds plus the fifth plaintext measurement. It omits missing stability data and cannot establish release readiness. Retain the output after any failure. A new run needs a fresh directory. The launcher fetches the locked crates and installs diagnostic tools before disconnecting the runner from the bridge. It copies source snapshots into the container and rebuilds the previous server, the alternative adapter and the previous transaction path there. The current lab compares a direct call to the prepared Axum router with the previous Tower adapter and a separate oneshot variant. All three keep TCP_NODELAY. The earlier series disabled that option on its previous server. It uses no host source mounts or published ports. The disposable PostgreSQL cluster shares the runner's loopback interface. Each measurement gets a newly created database. The containers are removed on exit.

The check first races two buyers for one unit of stock and forces a write constraint failure. It checks P05's structured failure separately from the other targets' empty responses. This database is discarded before accounting starts. For the new workload PostgreSQL counts the full order mutation as one WITH statement. The observer still checks each resulting table. The independent four-client diagnostic after the stability tests repeats the 200/s schedule with both listeners and two identical Axum processes. Retain the original five primary windows.

During the matrix, the observer samples active PostgreSQL backends every 50 ms. It keeps only event categories. Each measured loop records its start and end, Linux guest I/O pressure totals and cluster WAL counter changes. Reads of the counters occur outside the timed interval. A statistics flush may cross a window boundary. Examine sequences of windows as well as totals. The observer retains diagnostics if the driver aborts. A completed matrix with unexpected responses records the failures, exits unsuccessfully and cannot qualify the affected comparisons. A new measurement starts with a fresh database. Never replay a timed-out write on the old state.

The [lab protocol](../tools/perf_lab.py) restricts clients to CPUs 6–9, Rust servers to 2–5 and PostgreSQL to 0–1 and 10–11. On a VM these are guest CPU assignments. Host scheduling, power limits and the backing disk can still affect all three. Keep instruction counting, syscall tracing and wall-clock tests separate. Compare the [decision](adr/0018-latency.md) and [recorded results](evidence/P18.08.md) before generalizing to other hosts.

### P18.08c · Check placement and WAL storage

Use the [focused run](../tools/perf_focus.py) to investigate four-client scheduling and durable writes. Pass an existing directory on a disposable, durable volume that Docker can mount. The launcher creates a unique child there, binds only that child to the second database container and checks the `pg_wal` symlink. The host directory must allow the container to initialize and write the WAL. Keep its parent outside the checkout. The default launcher still uses Docker-managed storage throughout.

```sh
.venv/bin/python -B tools/perf_lab_host.py target/p1808c/rebuild --wal-root /mnt/bench
.venv/bin/python -B tools/perf_focus_report.py target/p1808c/rebuild
.venv/bin/python -B tools/perf_focus_report.py docs/evidence/P18.08c --partial
```

1. Build the release executables once. Record their digests. Run five direct transaction profiles on a new default cluster, then five on a new cluster with a separate WAL path. Verify the commit, rollback, stock and outbox totals. Both clusters require `fsync`, synchronous commit, full-page writes and `fdatasync`. Check the actual host mount type and physical device separately. A bind mount can share a disk or cross a VM file server.
2. Run the stock race, rollback checks and short matrix. Rotate four-client Axum and Rustra measurements with and without per-thread placement. Inside the normal CPU sets, the two Tokio workers use guest CPUs 2 and 4 and the fixed-rate client threads use 6, 8, 7 and 9 in that order. The closed-loop Rust driver retains its normal client CPU set. These are diagnostic settings. They do not change Rustra applications.
3. Run five full rounds with the separate WAL and fixed workers, then the 50/s plaintext check. This combined run cannot attribute changes to one factor. The [report](../tools/perf_focus_report.py) separates the placement and storage controls from the full schedule. It retains all unqualified windows and correlates explicit slow commits by UTC completion time. Only timestamps, durations and allowlisted SQL verbs are retained from the PostgreSQL log.
4. The [time-limited archive](evidence/P18.08c.md) contains four complete rounds and a fifth plaintext series at 200/s. Its unmodified interrupted stream is named `partial.jsonl`. Only `--partial` accepts this layout, and it requires the final wait samples and balanced SQL totals. Never fill gaps using another run. The two-hour stability test is part of the full P18.08 launcher.

### P18.09 · Hosted Linux comparison

The [hosted workflow](../.github/workflows/performance-hosted.yml) runs only on a push to `codex/p1809-hosted` in the project repository with `[p1809]` in the head commit message. A standalone reproduction needs a disposable Linux host with four logical CPUs numbered 0–3, Docker with cgroup v2, Linux I/O pressure statistics, Python and the [pinned packages](../tools/perf-requirements.txt). Use a new output directory.

```sh
.venv/bin/python -Bu tools/perf_hosted.py launch --out target/p1809/rebuild
.venv/bin/python -B tools/perf_hosted_report.py target/p1809/rebuild
```

The [runner](../tools/perf_hosted.py) disconnects the build container from the Docker bridge before the offline release build and shares only loopback with each disposable PostgreSQL cluster. CPUs 0 and 1 run the server, CPU 2 runs the driver and CPU 3 runs PostgreSQL. CPU sets refer to guest vCPUs. Host scheduling, storage and other tenants can affect results. Use the same VM for screening and the independent trials.

1. Compare Axum, the G07 listener and a listener that borrows one router per connection during synchronous dispatch. Rotate the order across five trials at each width. Require all timed windows to qualify, four-client scheduled p99 to improve over G07, both p99 medians within 10% of Axum and 5% of G07, and throughput at least 95% of both controls at each width. Otherwise keep G07.
2. Compare `fdatasync` with `open_datasync` on Docker-managed storage. Alternate order over five pairs of fresh clusters, using G07 throughout. Verify fsync, synchronous commit and full-page writes. Check 1,056 transactions per trial including warm-up, then run four clients writing 24 requests/s for 42 seconds after warm-up. Select the alternative only if all ten write windows qualify and **both** median commit p99 and scheduled write p99 improve. PostgreSQL [accounts for synchronization in the write](https://www.postgresql.org/docs/17/runtime-config-wal.html#GUC-WAL-SYNC-METHOD) with `open_datasync`. Inspect WAL write time alongside separate sync counters.
3. Use a fresh cluster for the selected pair. Rehearse all 34 combinations, including concurrent reservations and forced outbox failure. Execute the full five-round schedule with workload order, load, time limits and [thresholds](adr/0016-measurements.md) unchanged. Follow with the 50/s diagnostic. Only the independent matrix supports a primary verdict. The [report generator](../tools/perf_hosted_report.py) checks the selected pair against both screens and rejects missing trials, invalid SQL effects or inconsistent configuration.

## Reading the results

- The Rust throughput driver uses one OS thread per connection. It checks status, media type, length and all 14 body bytes. The one-second warm-up is excluded. It reports fully completed successes in the next five seconds. Tests include bad status, length, type, content and truncation.
- The fixed-rate runner warms up for two seconds. Connection setup and database reset are outside each measured interval. Deadlines are staggered by client. Every scheduled request contributes latency, including scheduler delay. The driver records the p99 dispatch delay separately, the first unexpected error and counts by exception type. On a transport error it closes the affected HTTP connection and leaves the failed request in the results. Only the next scheduled operation can reconnect. No mutation is retried. Expected denials count as correct decisions but are excluded from successful response rates. Sample latencies, percentile values, dispatched-late counts and elapsed windows are retained. The stable input rules and minimum run count are in the ADR.
- Server CPU is the change in process user and system time divided by measured wall time. One fully occupied logical processor represents 100%. Very small changes can round to zero. RSS is the process resident set sampled after the window. Cold time starts before launching the server and ends after the first validated response. It includes local client and process overhead. Idle RSS follows connection close and 250 ms of settling. Shutdown runs from a stdin signal to a successful process exit. Cached filesystem pages are retained.
- For clean and edited builds use identical offline release settings, a warm registry, incremental compilation enabled and five jobs. The harness creates a new temporary source copy and empty output for each trial, then edits the same startup string in each copy. Fetch, snapshot and cleanup time are excluded. Timed builds alternate order.
- The [allocation harness](../fixtures/performance/control.rs) uses [stats_alloc](https://docs.rs/stats_alloc/0.1.10/stats_alloc/) in separate instrumented binaries. After 16 warm requests it samples 128 requests over one connection. Process-wide counters can include background activity. Numbers are allocations, reallocations and allocated bytes per call. They are distinct from retained memory. For DI the six columns of `injection.txt` pair direct and wired calls for allocations, reallocations and bytes in each batch. The single-threaded counter tests a real heap allocation before measuring. The static graph uses `wire!` and ordinary constructors.
- [Coverage](../tools/perf_coverage.py) builds and runs the core unit and integration test executables with rustc source-based instrumentation, merges the profiles with LLVM and checks the full library source inventory. Missing files and coverage at or below 90% fail.

## Stability

The [soak server](../fixtures/performance/src/main.rs) performs a bounded request to an asynchronous worker and waits for completion. The [supervisor](../tools/perf_soak.py) records limits before starting, then observes the real listener, [Tokio live tasks](https://docs.rs/tokio/latest/tokio/runtime/struct.RuntimeMetrics.html#method.num_alive_tasks), queue depth, process RSS and established sockets. The observation channel is separate from the workload. One-second samples cannot detect every sub-second peak. Each ten-second row contains maxima, errors, request count, delay percentiles and raw latency examples. Compare trends across the full run. A growth flag requires investigation. After closing clients, the supervisor checks for zero queue and connections and a return to the original task count. The ten-second deadline covers drain and process exit. A file without the terminal passed record is incomplete.
