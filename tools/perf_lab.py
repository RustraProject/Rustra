"""P18.08 Linux lab. Only run inside a disposable, loopback-only namespace."""

import argparse
import json
import os
import re
import secrets
import subprocess
import sys
import tempfile
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from itertools import pairwise
from pathlib import Path
from threading import Barrier

from perf_bodies import benchmark
from perf_build import binary
from perf_common import BIN, OUT, Child, clock, describe, emit, latency
from perf_interleave import latency_control
from perf_run import (
    CASES,
    RESET,
    SETUP,
    WARM,
    check,
    connection,
    expected,
    issue,
    modes,
    paced,
    process,
    run,
    verify_state,
)

SERVER = {2, 3, 4, 5}
CLIENT = {6, 7, 8, 9}
DATABASE = {0, 1, 10, 11}


def isolate(server=SERVER, client=CLIENT, database=DATABASE):
    if {p.name for p in Path("/sys/class/net").iterdir()} != {"lo"}:
        raise RuntimeError("The benchmark namespace must have loopback only")
    if os.sched_getaffinity(0) != server | client:
        raise RuntimeError("Unexpected lab cpuset")
    os.sched_setaffinity(0, client)
    os.environ["RUSTRA_PERF_SERVER_CPUS"] = ",".join(map(str, sorted(server)))
    OUT.mkdir(exist_ok=True, parents=True)
    return {
        "client_cpus": sorted(os.sched_getaffinity(0)),
        "server_cpus": sorted(server),
        "postgres_cpus": sorted(database),
        "interfaces": ["lo"],
        "kernel": os.uname().release,
        **describe(),
    }


@contextmanager
def fresh_database():
    name = "rustra_lab_" + secrets.token_hex(8)
    password = Path("/tmp/lab-password").read_text().strip()

    def sql(statement, database=name):
        result = subprocess.run(
            [
                "psql",
                "-XAtq",
                "-v",
                "ON_ERROR_STOP=1",
                "-h",
                "127.0.0.1",
                "-U",
                "postgres",
                "-d",
                database,
            ],
            check=False,
            input=statement,
            text=True,
            capture_output=True,
            timeout=30,
            env=dict(os.environ, PGPASSWORD=password, PGCONNECT_TIMEOUT="5"),
        )
        if result.returncode:
            raise RuntimeError(result.stderr[:400])
        return result.stdout.strip()

    sql("CREATE DATABASE " + name, "postgres")
    try:
        version = sql(
            "SELECT current_setting('server_version_num'),current_setting('fsync'),current_setting('synchronous_commit'),current_setting('track_io_timing'),current_setting('track_wal_io_timing')"
        )
        if version != "170012|on|on|on|on":
            raise RuntimeError(f"Unexpected PostgreSQL settings: {version}")
        sql("CREATE EXTENSION pg_stat_statements; " + SETUP)
        yield f"postgres://postgres:{password}@127.0.0.1:5432/{name}", sql
    finally:
        sql("DROP DATABASE " + name + " WITH (FORCE)", "postgres")


def instructions(mode):
    # Callgrind runs apart from wall-clock trials. Ignore startup and warm-up.
    with tempfile.TemporaryDirectory() as work:
        path = Path(work) / "counts"
        child = Child(
            [
                "valgrind",
                "--quiet",
                "--tool=callgrind",
                "--callgrind-out-file=" + str(path),
                binary("plain", mode),
            ]
        )
        try:
            with connection(child, "hello") as client:
                for i in range(32):
                    check(issue(client, "hello", i), expected("hello", i))
                subprocess.run(
                    ["callgrind_control", "--zero", str(child.proc.pid)],
                    check=True,
                    timeout=15,
                    capture_output=True,
                )
                for i in range(1024):
                    check(issue(client, "hello", i), expected("hello", i))
                subprocess.run(
                    ["callgrind_control", "--dump", str(child.proc.pid)],
                    check=True,
                    timeout=15,
                    capture_output=True,
                )
            child.stop(15)
        finally:
            child.abort()
        dump = Path(str(path) + ".1")
        total = next(
            int(line.split()[1])
            for line in dump.read_text().splitlines()
            if line.startswith("totals:")
        )
        entries = self_counts(dump.read_text().splitlines())
        if sum(entries.values()) != total or total <= 0:
            raise RuntimeError(
                f"Instruction reconciliation failed {sum(entries.values())} vs {total}"
            )
        return {
            "requests": 1024,
            "ir": total,
            "self": [
                {"ir": value, "symbol": name[:250]}
                for name, value in entries.most_common(55)
            ],
        }


def self_counts(lines):
    # For single-event Ir dumps the line after calls= carries inclusive cost.
    # Counting it again would charge the caller for the callee's work.
    names = {}
    counts = Counter()
    current = None
    inclusive = False
    for line in lines:
        if match := re.fullmatch(r"(c?)fn=\((\d+)\)(?: (.+))?", line):
            callee, key, name = match.groups()
            if name:
                names[key] = name
            if not callee:
                current = key
        elif line.startswith("calls="):
            inclusive = True
        elif current and re.fullmatch(r"[+*\d-]+ \d+", line):
            if not inclusive:
                counts[current] += int(line.split()[1])
            inclusive = False
    result = Counter()
    for key, count in counts.items():
        result[names[key]] += count
    return result


def validate_stages(rows):
    if len(rows) != 1024:
        raise ValueError("Missing transaction profile samples")
    for i, row in enumerate(rows):
        if (
            len(row) != 5
            or row[0] != int(i % 4 == 3)
            or min(row[1:]) < 0
            or sum(row[1:4]) != row[4]
        ):
            raise ValueError("Inconsistent transaction timing")
    metrics = {}
    for index, key in enumerate(
        ["outcome", "acquire_begin", "mutations", "finish", "total"]
    ):
        if index:
            metrics[key] = latency([round(r[index] / 1000) for r in rows])
    for flag, key in enumerate(("commit", "rollback")):
        metrics[key] = latency([round(r[3] / 1000) for r in rows if r[0] == flag])
    return metrics


WAL = """SELECT json_build_object('wal_bytes',wal_bytes,'writes',wal_write,'syncs',wal_sync,
 'write_ms',wal_write_time,'sync_ms',wal_sync_time,
 'checkpoints',(SELECT num_timed+num_requested FROM pg_stat_checkpointer))
 FROM pg_stat_wal;"""
STATEMENTS = """SELECT json_agg(q) FROM (
 SELECT split_part(upper(trim(query)),' ',1) AS operation,sum(calls) AS calls,
 round(sum(total_exec_time)::numeric,3) AS total_ms,
 round(max(max_exec_time)::numeric,3) AS max_ms
 FROM pg_stat_statements
 WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
 AND upper(trim(query)) ~ '^(WITH RESERVED AS|INSERT INTO (ORDERS|OUTBOX|NOTES)|UPDATE|BEGIN|SET TRANSACTION|COMMIT|ROLLBACK)'
 GROUP BY 1 ORDER BY 1
) q;"""


def statements(sql):
    rows = json.loads(sql(STATEMENTS))
    return {r.pop("operation"): r for r in rows}


def wire_profile(mode):
    # Syscall counts only. No SQL, socket arguments or timings are logged.
    with fresh_database() as (db, sql):
        sql(RESET)
        result = subprocess.run(
            [
                "taskset",
                "--cpu-list",
                "2-5",
                "strace",
                "-f",
                "-c",
                "-e",
                "trace=sendto,sendmsg,writev",
                BIN / ("tx-" + mode),
            ],
            env=dict(os.environ, DATABASE_URL=db),
            capture_output=True,
            text=True,
            timeout=180,
            check=True,
        )
        validate_stages(
            [list(map(int, row.split())) for row in result.stdout.splitlines()]
        )
        state = verify_state(sql, "tx", 1056)
        calls = {
            row.split()[-1]: int(row.split()[3])
            for row in result.stderr.splitlines()
            if row.split() and row.split()[-1] in {"sendto", "sendmsg", "writev"}
        }
        if not calls:
            raise RuntimeError("Missing syscall counts")
        return {"calls": calls, "db": state}


def sql_profile(mode):
    with fresh_database() as (db, sql):
        sql(RESET)
        # Separate database per observation. The WAL counters are cluster-wide.
        before = json.loads(sql(WAL))
        command = [
            "taskset",
            "--cpu-list",
            os.environ["RUSTRA_PERF_SERVER_CPUS"],
            BIN / ("tx-" + mode),
        ]
        result = subprocess.run(
            command,
            env=dict(os.environ, DATABASE_URL=db),
            capture_output=True,
            text=True,
            timeout=120,
            check=True,
        )
        rows = [list(map(int, row.split())) for row in result.stdout.splitlines()]
        metrics = validate_stages(rows)
        state = verify_state(sql, "tx", 1056)
        after = json.loads(sql(WAL))
        calls = statements(sql)
        mutations = (
            {"INSERT": 2112, "UPDATE": 1056} if mode == "before" else {"WITH": 1056}
        )
        for key, n in {
            "BEGIN": 1056,
            **mutations,
            "COMMIT": 792,
            "ROLLBACK": 264,
        }.items():
            if calls.get(key, {}).get("calls", 0) != n:
                raise RuntimeError(f"Unexpected {key} count {calls}")
        return {
            "stages": metrics,
            "db": state,
            "statements": calls,
            "wal": {k: round(after[k] - v, 3) for k, v in before.items()},
        }


def small_stream(mode):
    path = BIN / ("bodies-before" if mode == "before" else "bodies")
    child = Child(path, PERF_TRANSPORT="raw" if mode == "raw" else "framework")
    try:
        gaps, durations = [], []
        with connection(child, "hello") as client:
            for i in range(8 + 256):
                start = clock()
                client.request("GET", "/ticks")
                response = client.getresponse()
                if (
                    response.status != 200
                    or response.getheader("transfer-encoding") != "chunked"
                ):
                    raise RuntimeError("Bad streaming headers")
                points = []
                for _ in range(5):
                    if response.read(5) != b"tick\n":
                        raise RuntimeError("Stream content mismatch")
                    points.append(clock())
                if response.read() != b"":
                    raise RuntimeError("Unexpected trailing frame")
                if i >= 8:
                    gaps.extend(round((b - a) * 1e6) for a, b in pairwise(points))
                    durations.append(round((points[-1] - start) * 1e6))
        child.stop()
    finally:
        child.abort()
    return {
        "count": len(durations),
        "gaps": latency(gaps),
        "over_20ms": sum(g > 20000 for g in gaps),
        "complete": latency(durations),
        "gap_samples_us": gaps[:16],
    }


def activity(rows):
    observed = Counter()
    for line in rows:
        if line.startswith("wait="):
            observed.update(line.strip().removeprefix("wait=").split(","))
    if not observed:
        raise RuntimeError("No PostgreSQL activity samples")
    return dict(observed)


@contextmanager
def observe(sql):
    # The observer excludes itself. Keep wait categories only, never SQL text.
    name = sql("SELECT current_database()")
    command = """SELECT 'wait=' || coalesce(string_agg(
    coalesce(wait_event_type || '/' || wait_event, 'active'), ','), 'idle')
    FROM pg_stat_activity WHERE datname=current_database() AND state='active'
    AND pid <> pg_backend_pid() AND backend_type='client backend'"""
    with tempfile.TemporaryFile(mode="w+t") as log:
        proc = subprocess.Popen(
            [
                "psql",
                "-XAtq",
                "-h",
                "127.0.0.1",
                "-U",
                "postgres",
                "-d",
                name,
            ],
            env=dict(
                os.environ, PGPASSWORD=Path("/tmp/lab-password").read_text().strip()
            ),
            stdout=log,
            stdin=subprocess.PIPE,
            text=True,
        )
        samples = {}
        try:
            proc.stdin.write(command + "\n\\watch 0.05\n")
            proc.stdin.close()
            yield samples, log
            if proc.poll() is not None:
                raise RuntimeError("PostgreSQL observer stopped early")
        finally:
            proc.terminate()
            proc.wait(timeout=10)
            log.seek(0)
            samples.update(activity(log))


def pressure():
    # PSI is guest-wide. The full counter tracks time when all non-idle
    # tasks were stalled on I/O. It is not a per-statement stopwatch.
    values = {}
    for line in Path("/proc/pressure/io").read_text().splitlines():
        values[line.split()[0]] = int(line.rsplit("=", 1)[1])
    return values


def delta(first, last):
    return {k: round(last[k] - v, 3) for k, v in first.items()}


def monitor(sql, log):
    # Snapshot counters outside the timed interval. The psql observer
    # flushes a line every poll. pread leaves the writer's offset alone.
    def measure(child, clients, pool, case, rate, seconds):
        before = json.loads(sql(WAL))
        offset = os.fstat(log.fileno()).st_size
        psi = pressure()
        start = time.time_ns() // 1000
        data = paced(child, clients, pool, case, rate, seconds)
        end = time.time_ns() // 1000
        io = delta(psi, pressure())
        size = os.fstat(log.fileno()).st_size - offset
        lines = os.pread(log.fileno(), size, offset).decode().splitlines()
        data["observation"] = {
            "start_utc_us": start,
            "end_utc_us": end,
            "io_stall_us": io,
            "activity": activity(lines),
            "wal_delta": delta(before, json.loads(sql(WAL))),
        }
        return data

    return measure


def stock_error(target, response):
    if target != "p05":
        check(response, (500, b""))
        return
    status, payload = response
    body = json.loads(payload)
    if (
        status != 500
        or not body.pop("trace_id", None)
        or body
        != {
            "code": "internal_error",
            "message": "Internal service error",
        }
    ):
        raise RuntimeError("Unexpected P05 error envelope")


def stock_contract():
    # Keep destructive fixture setup and expected errors out of measurement counters.
    with fresh_database() as (url, sql):
        for target in modes("tx"):
            sql(RESET + "UPDATE inventory SET stock=1;")
            with process("tx", target, url) as child:
                ready = Barrier(2, timeout=5)

                def reserve(child=child, ready=ready):
                    with connection(child, "tx") as client:
                        ready.wait()
                        return issue(client, "tx", 0)

                with ThreadPoolExecutor(max_workers=2) as pool:
                    jobs = [pool.submit(reserve) for _ in range(2)]
                    responses = sorted(job.result(timeout=10) for job in jobs)
                check(responses[0], (200, b"committed"))
                stock_error(target, responses[1])
                if (
                    sql(
                        "SELECT stock,(SELECT count(*) FROM orders),(SELECT count(*) FROM outbox) FROM inventory"
                    )
                    != "0|1|1"
                ):
                    raise RuntimeError("Two buyers consumed the same unit")
                sql(
                    RESET
                    + "ALTER TABLE outbox ADD CONSTRAINT force_failure CHECK (false);"
                )
                with connection(child, "tx") as client:
                    stock_error(target, issue(client, "tx", 0))
                verify_state(sql, "tx", 0)
                sql("ALTER TABLE outbox DROP CONSTRAINT force_failure;")
            print("Stock race and forced rollback passed", target, flush=True)


def matrix(file, quick):
    if quick:
        stock_contract()
    with fresh_database() as (url, sql):
        initial = json.loads(sql(WAL))
        waits = {}
        try:
            with observe(sql) as (waits, log):
                return run(
                    file,
                    url,
                    sql,
                    list(CASES),
                    quick,
                    [],
                    measure=monitor(sql, log),
                    retain_errors=not quick,
                )
        finally:
            final = json.loads(sql(WAL))
            emit(
                file,
                kind="waits",
                sample_interval_ms=50,
                activity=waits,
                wal_delta=delta(initial, final),
            )
            emit(file, kind="postgres", statements=statements(sql), wal=final)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "phase",
        choices=[
            "profile",
            "wire",
            "sql",
            "stream",
            "large",
            "check",
            "trials",
            "steady",
            "interleaved",
            "latency",
            "smoke",
            "long",
        ],
    )
    args = parser.parse_args()
    config = isolate()
    if (OUT / (args.phase + ".jsonl")).exists():
        parser.error(
            "Use a fresh lab output directory to avoid overwriting a completed or interrupted phase"
        )
    if args.phase == "latency":
        return latency_control(
            *CASES["hello"], config=config, output=OUT / "latency.jsonl"
        )
    if args.phase == "large":
        return benchmark(OUT / "large.jsonl", ["raw", "before", "framework"], config)
    if args.phase in {"steady", "interleaved", "smoke", "long"}:
        command = {
            "steady": ["perf_run.py", "--steady"],
            "interleaved": ["perf_interleave.py"],
        }.get(args.phase, ["perf_soak.py", args.phase])

        subprocess.run(
            [sys.executable, "-B", "tools/" + command[0], *command[1:]], check=True
        )
        return
    with (OUT / (args.phase + ".jsonl")).open("x", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            **config,
            postgres="17.12",
            cases=CASES,
            pool=8,
            revision="P18.08b",
            mutations="reserved-cte",
            warmup=WARM,
            check=args.phase == "check",
            valgrind=subprocess.check_output(
                ["valgrind", "--version"], text=True
            ).strip(),
        )
        try:
            if args.phase in {"check", "trials"}:
                errors = matrix(file, args.phase == "check")
                if errors:
                    emit(file, kind="completed_with_failures", errors=errors)
                    raise SystemExit(
                        f"Retained {errors} unexpected errors in the matrix"
                    )
            else:
                targets, measure = {
                    "profile": (["raw", "before", "direct", "framework"], instructions),
                    "wire": (["before", "framework"], wire_profile),
                    "sql": (["before", "framework"], sql_profile),
                    "stream": (["raw", "before", "framework"], small_stream),
                }[args.phase]
                for i in range(5):
                    offset = i % len(targets)
                    for mode in targets[offset:] + targets[:offset]:
                        emit(
                            file,
                            kind=args.phase,
                            trial=i + 1,
                            target=mode,
                            **measure(mode),
                        )
                    print(args.phase, i + 1, flush=True)
        except Exception as error:
            emit(file, kind="failed", error=type(error).__name__)
            raise
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
