"""Run a fixed-rate workload and audit resource ceilings and drain."""

import argparse
import time
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPConnection
from itertools import pairwise

import psutil
from perf_common import BIN, EXE, OUT, Child, clock, describe, emit, latency

PROFILES = {"smoke": 120, "long": 7200}
LIMITS = {"rss": 96 * 1024**2, "tasks": 24, "connections": 4, "queue": 32}
DEADLINE = 10
RATE = 40
LANES = 4
WARM = 10
WINDOW = 10


def audit(row, limits=LIMITS):
    for key, maximum in limits.items():
        if not 0 <= row[key] <= maximum:
            raise RuntimeError(f"{key} outside [0,{maximum}]: {row[key]}")


def sample(child):
    child.send("sample")
    tasks, depth = map(int, child.line().split())
    count = sum(
        x.status == psutil.CONN_ESTABLISHED and x.laddr.port == child.port
        for x in child.stats.net_connections(kind="tcp")
    )
    return {"tasks": tasks, "queue": depth, "connections": count, "rss": child.rss()}


def idle(row, base):
    return row["tasks"] == base["tasks"] and row["queue"] == row["connections"] == 0


def growing(history):
    # Flag strictly rising samples and sustained upward shifts in block minima.
    if len(history) < 6:
        return []
    size = len(history) // 6
    flags = []
    for metric in ("rss", "tasks", "connections", "queue"):
        values = [row[metric] for row in history]
        minima = [min(values[i * size : (i + 1) * size]) for i in range(6)]
        if all(a < b for a, b in pairwise(minima)):
            flags.append(metric)
    return flags


def lane(conn, index, start):
    times = []
    errors = 0
    worst = 0
    for i in range(index, RATE * WINDOW, LANES):
        due = start + i / RATE
        time.sleep(max(0, due - clock()))
        worst = max(worst, clock() - due)
        try:
            conn.request("GET", "/work")
            response = conn.getresponse()
            correct = response.read() == b"done" and response.status == 200
        except (OSError, EOFError):
            correct = False
        times.append(round((clock() - due) * 1e6))
        errors += not correct
    return times, errors, worst


def measure(child, stream, seconds):
    base = sample(child)
    emit(stream, kind="baseline", **base)
    audit(base)
    if not idle(base, base):
        raise RuntimeError("Idle baseline contains work")
    clients = [HTTPConnection("127.0.0.1", child.port, timeout=3) for _ in range(LANES)]
    history = []
    try:
        with ThreadPoolExecutor(max_workers=LANES) as pool:
            origin = clock() + 0.1
            for offset in range(-WARM, seconds, WINDOW):
                start = origin + WARM + offset
                futures = [
                    pool.submit(lane, c, i, start) for i, c in enumerate(clients)
                ]
                points = []
                for tick in range(WINDOW):
                    time.sleep(max(0, start + tick + 0.5 - clock()))
                    row = sample(child)
                    points.append(row)
                    if any(row[k] > v for k, v in LIMITS.items()):
                        emit(stream, kind="breach", offset=offset, **row)
                        audit(row)
                batches = [f.result(timeout=5) for f in futures]
                samples = [v for values, _, _ in batches for v in values]
                errors = sum(n for _, n, _ in batches)
                late = round(1000 * max(delta for _, _, delta in batches))
                high = {k: max(p[k] for p in points) for k in LIMITS}
                emit(
                    stream,
                    kind="warm" if offset < 0 else "window",
                    offset=offset,
                    count=len(samples),
                    errors=errors,
                    max_lag_ms=late,
                    sample_us=samples[:4],
                    **latency(samples),
                    **high,
                )
                if errors or len(samples) != RATE * WINDOW or late > 1000:
                    raise RuntimeError("Workload errors or missed schedule")
                if offset >= 0:
                    history.append(high)
            time.sleep(max(0, origin + WARM + seconds - clock()))
    finally:
        for conn in clients:
            conn.close()
    stopped = clock()
    while True:
        after = sample(child)
        audit(after)
        if idle(after, base):
            break
        if clock() - stopped >= DEADLINE:
            raise RuntimeError(f"Did not drain: {after}")
        time.sleep(0.05)
    drain = clock() - stopped
    stop = child.stop(max(0, DEADLINE - drain))
    flags = growing(history)
    emit(
        stream,
        kind="drain",
        drain_ms=round(drain * 1000),
        stop_us=stop,
        growth=flags,
        **after,
    )
    if clock() - stopped > DEADLINE or flags:
        raise RuntimeError("Drain deadline or resource growth requires investigation")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("profile", choices=PROFILES)
    parser.add_argument("--seconds", type=int)
    args = parser.parse_args()
    duration = args.seconds if args.seconds is not None else PROFILES[args.profile]
    if duration < WINDOW or duration % WINDOW:
        parser.error("Use a positive multiple of ten seconds")
    OUT.mkdir(exist_ok=True, parents=True)
    name = args.profile if args.seconds is None else f"custom-{duration}"
    with (OUT / f"{name}.jsonl").open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            started_utc=time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            profile=name,
            seconds=duration,
            window=WINDOW,
            warmup=WARM,
            rate=RATE,
            clients=LANES,
            limits=LIMITS,
            deadline=DEADLINE,
            **describe(),
        )
        child = Child(BIN / ("soak" + EXE))
        try:
            measure(child, file, duration)
        except Exception as error:
            emit(file, kind="failed", error=str(error))
            raise
        finally:
            child.abort()
        emit(file, kind="passed", seconds=duration)


if __name__ == "__main__":
    main()
