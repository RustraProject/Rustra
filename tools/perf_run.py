"""Matched P18 release trials on isolated loopback targets."""

import argparse
import json
import os
import subprocess
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from http.client import HTTPConnection, HTTPException

import websockets
from perf_build import binary
from perf_common import BIN, EXE, OUT, Child, clock, describe, emit, latency
from postgres import temporary_postgres
from reference_support import sql
from websockets.exceptions import WebSocketException
from websockets.sync.client import connect

# Aggregate input/sec and measured seconds. Fixed before testing both targets.
CASES = {
    "hello": (200, 10),
    "json": (160, 8),
    "auth": (160, 8),
    "read": (48, 21),
    "write": (24, 42),
    "tx": (24, 42),
    "ws": (80, 15),
}
WARM = 2
SQL_CASES = {"read", "write", "tx"}
RECORD = b'{"name":"Ada","email":"ada@example.test"}'
FRAME = "x" * 64
SETUP = """
CREATE TABLE inventory(id int PRIMARY KEY, stock int NOT NULL, name text NOT NULL);
CREATE TABLE notes(body text NOT NULL);
CREATE TABLE orders(id bigserial PRIMARY KEY,sku int REFERENCES inventory);
CREATE TABLE outbox(order_id bigint UNIQUE REFERENCES orders);
"""
RESET = """
TRUNCATE outbox, orders, notes, inventory RESTART IDENTITY;
INSERT INTO inventory VALUES (1,1000000,'book');
"""
STATE = """
SELECT (SELECT count(*) FROM notes WHERE body='hello'),
       (SELECT count(*) FROM orders),
       (SELECT count(*) FROM outbox),
       (SELECT stock FROM inventory WHERE id=1),
       (SELECT count(*) FROM notes WHERE body<>'hello')+(SELECT count(*) FROM orders WHERE sku<>1);
"""


def check(actual, wanted):
    if actual != wanted:
        raise ValueError(f"Expected {wanted!r}, received {actual!r}")
    return 200 <= actual[0] < 300


def expected(case, i):
    return {
        "hello": (200, b"Hello, Rustra!"),
        "json": (200, RECORD),
        "read": (200, b"book"),
        "write": (201, b""),
        "auth": (403 if i % 4 == 3 else 204, b""),
        "tx": (200, b"rolled_back" if i % 4 == 3 else b"committed"),
        "ws": (200, FRAME),
    }[case]


def stable(n, errors, elapsed, seconds, missed):
    return (
        n >= 1000
        and not errors
        and missed < n / 100
        and abs(elapsed - seconds) <= seconds * 0.01
    )


def verify_state(query, case, n):
    orders = n - n // 4 if case == "tx" else 0
    notes = n if case == "write" else 0
    state = query(STATE)
    if state != f"{notes}|{orders}|{orders}|{1_000_000 - orders}|0":
        raise ValueError(f"Unexpected SQL effects for {case} after {n} calls: {state}")
    return state


def request(client, method, url, data=None, headers=None):
    client.request(method, url, data, headers or {})
    response = client.getresponse()
    content = response.read()
    return response.status, content


def issue(client, case, i):
    if case == "ws":
        client.send(FRAME)
        return 200, client.recv(timeout=3)
    if case == "json":
        return request(
            client, "POST", "/json", RECORD, {"Content-Type": "application/json"}
        )
    if case == "auth":
        return request(
            client,
            "GET",
            "/auth/demo",
            headers={"x-identity": "reader" if i % 4 == 3 else "writer"},
        )
    if case == "tx":
        return request(client, "POST", "/tx/rollback" if i % 4 == 3 else "/tx/commit")
    return request(client, "POST" if case == "write" else "GET", "/" + case)


@contextmanager
def connection(child, case):
    if case == "ws":
        with connect(
            f"ws://127.0.0.1:{child.port}/ws",
            compression=None,
            proxy=None,
            ping_interval=None,
            open_timeout=5,
            close_timeout=2,
            max_queue=8,
        ) as client:
            yield client
    else:
        client = HTTPConnection("127.0.0.1", child.port, timeout=4)
        try:
            client.connect()
            yield client
        finally:
            client.close()


@contextmanager
def process(case, mode, db, count=False):
    path = binary("plain" if case == "hello" else "api", mode, count)
    child = Child(path, DATABASE_URL=db, PERF_TRANSPORT=case)
    try:
        yield child
    finally:
        try:
            if child.proc.poll() is None:
                child.stop()
            elif child.proc.returncode:
                raise RuntimeError(f"Abnormal termination of {path.name}")
        finally:
            child.abort()


def modes(case):
    return ["raw", "framework", "p05"] if case in SQL_CASES else ["raw", "framework"]


def preflight(db, query, cases):
    for case in cases:
        for mode in modes(case):
            if case in SQL_CASES:
                query(RESET)
            with process(case, mode, db) as child, connection(child, case) as client:
                for i in range(4):
                    check(issue(client, case, i), expected(case, i))
                if case == "json":
                    for data in (
                        b'{"name":"","email":"ada@example.test"}',
                        b'{"name":"Ada","email":"bad"}',
                    ):
                        check(
                            request(
                                client,
                                "POST",
                                "/json",
                                data,
                                {"Content-Type": "application/json"},
                            ),
                            (422, b""),
                        )
                if case == "auth":
                    check(request(client, "GET", "/auth/demo"), (401, b""))
                    check(
                        request(
                            client,
                            "GET",
                            "/auth/other",
                            headers={"x-identity": "writer"},
                        ),
                        (403, b""),
                    )
                if mode == "p05":
                    check(request(client, "GET", "/users"), (200, b"[]"))
                if case in SQL_CASES:
                    verify_state(query, case, 4)
                if case == "hello":
                    check(request(client, "GET", "/missing"), (404, b""))
                    client.request("GET", "/hello")
                    response = client.getresponse()
                    if (
                        response.getheader("content-type")
                        != "text/plain; charset=utf-8"
                    ):
                        raise ValueError("Wrong content type")
                    check((response.status, response.read()), expected(case, 0))
    print("Release contracts and side effects passed", flush=True)


def lane(client, case, index, width, n, rate, start):
    if placement := os.environ.get("RUSTRA_PERF_CLIENT_CPUS"):
        cpu = int(placement.split(",")[index])
        os.sched_setaffinity(0, {cpu})
        if os.sched_getaffinity(0) != {cpu}:
            raise RuntimeError("Unexpected load-generator thread placement")
    times = []
    faults = Counter()
    dispatch = []
    errors = successes = missed = 0
    first = None
    for i in range(index, n, width):
        due = start + i / rate
        delay = due - clock()
        if delay > 0:
            time.sleep(delay)
        lag = clock() - due
        missed += lag > 1 / rate
        dispatch.append(round(lag * 1e6))
        try:
            successes += check(issue(client, case, i), expected(case, i))
        except (
            OSError,
            EOFError,
            ValueError,
            HTTPException,
            WebSocketException,
        ) as error:
            errors += 1
            faults[type(error).__name__] += 1
            if first is None:
                first = type(error).__name__ + ": " + str(error)[:150]
            # A timed-out HTTP request can leave the connection awaiting a response.
            # Discard that socket. Only the next scheduled operation may reconnect.
            if case != "ws" and isinstance(error, (OSError, EOFError, HTTPException)):
                client.close()
        times.append(round((clock() - due) * 1e6))
    return times, successes, errors, missed, first, faults, dispatch


def timing_components(total, dispatch):
    # Compute each duration from the same observation before ranking.
    round_trip = [t - d for t, d in zip(total, dispatch, strict=True)]
    if min(round_trip) < 0:
        raise ValueError("Completion preceded dispatch")
    return {
        "dispatch_p99_us": latency(dispatch)["p99_us"],
        "roundtrip_p99_us": latency(round_trip)["p99_us"],
    }


def paced(child, clients, pool, case, rate, seconds):
    n = rate * seconds
    start = clock() + 0.03
    cpu = child.cpu()
    work = [
        pool.submit(lane, c, case, i, len(clients), n, rate, start)
        for i, c in enumerate(clients)
    ]
    batches = [future.result(timeout=seconds + 15) for future in work]
    time.sleep(max(0, start + seconds - clock()))
    elapsed = clock() - start
    cpu_seconds = child.cpu() - cpu
    times = [x for batch in batches for x in batch[0]]
    successes, errors, missed = (sum(row[i] for row in batches) for i in range(1, 4))
    return dict(
        count=len(times),
        success=successes,
        errors=errors,
        error_pct=round(errors * 100 / n, 4),
        fault=next((row[4] for row in batches if row[4]), None),
        faults=dict(sum((row[5] for row in batches), Counter())),
        **timing_components(times, [lag for row in batches for lag in row[6]]),
        lagged=missed,
        stable=stable(len(times), errors, elapsed, seconds, missed),
        elapsed_s=round(elapsed, 5),
        success_rps=round(successes / elapsed, 3),
        cpu_pct=round(cpu_seconds * 100 / elapsed, 3),
        rss=child.rss(),
        sample_us=times[:8],
        **latency(times),
    )


def allocations(child, client, case):
    def stats():
        child.send("sample")
        return list(map(int, child.line().split()))

    for i in range(16):
        check(issue(client, case, i), expected(case, i))
    stats()
    before = stats()
    n = 128
    for i in range(n):
        check(issue(client, case, i), expected(case, i))
    after = stats()
    values = [(b - a) / n for a, b in zip(before, after, strict=True)]
    return {
        "count": n,
        "allocations": values[0],
        "reallocations": values[1],
        "bytes": values[2],
    }


def fixed(case, mode, width, db, query, rate, seconds, *, measure=paced):
    if case in SQL_CASES:
        query(RESET)
    with process(case, mode, db) as child, ExitStack() as stack:
        clients = [stack.enter_context(connection(child, case)) for _ in range(width)]
        pool = stack.enter_context(ThreadPoolExecutor(max_workers=width))
        warm = paced(child, clients, pool, case, rate, WARM)
        if warm["errors"]:
            raise RuntimeError(f"Warm-up failed {warm}")
        if case in SQL_CASES:
            verify_state(query, case, rate * WARM)
            query(RESET)
            verify_state(query, case, 0)
        data = measure(child, clients, pool, case, rate, seconds)
        if case in SQL_CASES:
            data["db"] = verify_state(query, case, rate * seconds)
        return data


def startup(mode, db):
    path = binary("plain", mode)
    with process("hello", mode, db) as child:
        with connection(child, "hello") as client:
            check(issue(client, "hello", 0), expected("hello", 0))
            cold = round((clock() - child.start) * 1e6)
        time.sleep(0.25)
        rss = child.rss()
        stop = child.stop()
    return {
        "first_us": cold,
        "idle_rss": rss,
        "stop_us": stop,
        "size": path.stat().st_size,
    }


def drive(child, width, seconds):
    driver = subprocess.run(
        [BIN / ("perf-driver" + EXE), str(child.port), str(width), str(seconds)],
        capture_output=True,
        text=True,
        timeout=seconds + 10,
        check=False,
    )
    ok, errors = map(int, driver.stdout.split())
    return {
        "success": ok,
        "errors": errors,
        "exit": driver.returncode,
        "success_rps": round(ok / seconds, 3),
        "seconds": seconds,
    }


def throughput(mode, db, width, seconds):
    with process("hello", mode, db) as child:
        return drive(child, width, seconds)


def recorded(previous, kind, keys):
    return next(
        (
            row
            for row in previous
            if row["kind"] == kind and all(row[k] == v for k, v in keys.items())
        ),
        None,
    )


def resume_records(path):
    previous = [
        json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()
    ]
    config = previous[0]
    if (
        previous[-1]["kind"] != "failed"
        or config["check"]
        or config["cases"] != json.loads(json.dumps(CASES))
        or config["warmup"] != WARM
        or config["websockets"] != websockets.__version__
        or any(config[k] != v for k, v in describe().items())
    ):
        raise ValueError("Only resume the same interrupted full series")
    return previous


def run(file, db, query, cases, quick, previous, *, measure=paced, retain_errors=False):
    failures = 0
    preflight(db, query, cases)
    emit(file, kind="preflight", cases=cases)
    for trial in range(1, 2 if quick else 6):
        for case in cases:
            rate, seconds = CASES[case]
            if quick:
                seconds = 1
            targets = modes(case)
            shift = (trial - 1) % len(targets)
            targets = targets[shift:] + targets[:shift]
            for mode in targets:
                keys = {"trial": trial, "case": case, "target": mode}
                if case == "hello" and not recorded(previous, "startup", keys):
                    emit(file, kind="startup", **keys, **startup(mode, db))
                if recorded(previous, "heap", keys):
                    continue
                if case in SQL_CASES:
                    query(RESET)
                with (
                    process(case, mode, db, True) as child,
                    connection(child, case) as client,
                ):
                    data = allocations(child, client, case)
                    if case in SQL_CASES:
                        verify_state(query, case, 16 + data["count"])
                    emit(file, kind="heap", **keys, **data)
            for width in (1, 4):
                for mode in targets:
                    keys = {
                        "trial": trial,
                        "case": case,
                        "target": mode,
                        "clients": width,
                    }
                    if case == "hello" and not recorded(previous, "throughput", keys):
                        data = throughput(mode, db, width, 1 if quick else 5)
                        emit(file, kind="throughput", **keys, **data)
                        if data["errors"] or data["exit"]:
                            raise RuntimeError("Driver failed")
                    prior = recorded(previous, "paced", keys)
                    if prior and (
                        not prior["errors"] or recorded(previous, "recheck", keys)
                    ):
                        continue
                    data = fixed(
                        case, mode, width, db, query, rate, seconds, measure=measure
                    )
                    emit(file, kind="recheck" if prior else "paced", **keys, **data)
                    if data["errors"]:
                        failures += data["errors"]
                        if not retain_errors:
                            raise RuntimeError("Contract failure in timed run")
            print(f"Trial {trial}: {case} complete", flush=True)
    return failures


def steady(config=None):
    """Additional plaintext series if the 200/s schedule missed dispatch deadlines."""
    rate, seconds = 50, 20
    with (OUT / "steady.jsonl").open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            rate=rate,
            seconds=seconds,
            warmup=WARM,
            **(config or describe()),
        )
        preflight("", None, ["hello"])
        for trial in range(1, 6):
            for width in (1, 4):
                for mode in modes("hello")[:: (1 if trial % 2 else -1)]:
                    result = fixed("hello", mode, width, "", None, rate, seconds)
                    emit(
                        file,
                        kind="paced",
                        case="hello",
                        target=mode,
                        trial=trial,
                        clients=width,
                        **result,
                    )
                    if result["errors"]:
                        raise RuntimeError("Unexpected response in plaintext follow-up")
            print("Steady trial", trial, flush=True)
        emit(file, kind="passed")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--check",
        action="store_true",
        help="Short validation, never performance evidence",
    )
    parser.add_argument("--case", choices=CASES)
    parser.add_argument(
        "--steady",
        action="store_true",
        help="Additional five-trial plaintext series at 50/s",
    )
    parser.add_argument(
        "--resume",
        action="store_true",
        help="Continue a failed full run while retaining every attempt",
    )
    args = parser.parse_args()
    if args.resume and (args.case or args.check or args.steady):
        parser.error("--resume requires the full series")
    OUT.mkdir(exist_ok=True, parents=True)
    if args.steady:
        if args.check or args.case:
            parser.error("--steady runs independently")
        return steady()
    name = "validation" if args.check else "trials"
    if args.case:
        name += "-" + args.case
    cases = [args.case] if args.case else list(CASES)
    path = OUT / (name + ".jsonl")
    previous = resume_records(path) if args.resume else []
    with path.open("a" if previous else "w", encoding="utf-8") as file:
        emit(
            file,
            kind="resume" if previous else "configuration",
            cases=CASES,
            check=args.check,
            postgres="17.12",
            pool=8,
            warmup=WARM,
            websockets=websockets.__version__,
            frame_bytes=len(FRAME),
            queue=8,
            started_utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            **describe(),
        )
        try:
            with temporary_postgres() as (container, base, _):

                def query(statement):
                    return sql(container, "rustra", statement)

                query(SETUP)
                run(file, base + "/rustra", query, cases, args.check, previous)
        except Exception as error:
            emit(file, kind="failed", error=type(error).__name__)
            raise
        if any(r.get("errors") or r["kind"] == "failed" for r in previous):
            emit(file, kind="completed_with_failures")
            raise SystemExit(
                "Measurements complete with earlier failures. Review the retained records."
            )
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
