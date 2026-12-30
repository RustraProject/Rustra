"""Evaluate the write strategy with fixed and streamed 1 MiB responses."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack

from perf_build import binary
from perf_common import BIN, EXE, OUT, Child, clock, describe, emit
from perf_run import connection
from perf_variant import coalesced

PAYLOAD = b"x" * (1 << 20)
WARM = 1
SECONDS = 3


def receive(client, case):
    client.request("GET", "/" + case)
    reply = client.getresponse()
    if reply.status != 200 or reply.read() != PAYLOAD:
        raise ValueError(f"Bad {case} response")
    if case == "stream":
        if reply.getheader("transfer-encoding") != "chunked":
            raise ValueError("Missing chunked response")
    elif reply.getheader("content-length") != str(len(PAYLOAD)):
        raise ValueError("Incorrect content length")


def transfer(client, case, start):
    count = 0
    end = start + SECONDS
    while (sent := clock()) < end:
        receive(client, case)
        count += int(sent >= start and clock() <= end)
    return count


def measure(mode, case, width):
    path = (
        binary("bodies", mode)
        if mode in {"coalesced", "before"}
        else BIN / ("bodies" + EXE)
    )
    child = Child(path, PERF_TRANSPORT="raw" if mode == "raw" else "framework")
    try:
        with ExitStack() as stack:
            clients = [
                stack.enter_context(connection(child, case)) for _ in range(width)
            ]
            for client in clients:
                receive(client, case)
            pool = stack.enter_context(ThreadPoolExecutor(max_workers=width))
            start = clock() + WARM
            jobs = [pool.submit(transfer, client, case, start) for client in clients]
            counts = [job.result(timeout=WARM + SECONDS + 6) for job in jobs]
            if min(counts) == 0:
                raise RuntimeError("Idle client during body test")
            rss = child.rss()
        child.stop()
        return {
            "count": sum(counts),
            "mib_s": round(sum(counts) / SECONDS, 3),
            "rss": rss,
        }
    finally:
        child.abort()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--reuse",
        action="store_true",
        help="Use an already built matching coalesced binary",
    )
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    if not args.reuse:
        coalesced(bodies=True)
    benchmark(OUT / "bodies.jsonl", ["raw", "framework", "coalesced"], describe())


def benchmark(path, targets, config):
    with path.open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            warmup=WARM,
            seconds=SECONDS,
            bytes=len(PAYLOAD),
            chunk=16384,
            **config,
        )
        for trial in range(1, 6):
            shift = (trial - 1) % len(targets)
            for width in (1, 4):
                for case in ("large", "stream"):
                    for mode in targets[shift:] + targets[:shift]:
                        keys = {
                            "trial": trial,
                            "case": case,
                            "target": mode,
                            "clients": width,
                        }
                        try:
                            result = measure(mode, case, width)
                        except Exception as error:
                            emit(
                                file, kind="failed", **keys, fault=type(error).__name__
                            )
                            raise
                        emit(file, kind="transfer", **keys, **result)
            print("Body trial", trial, flush=True)
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
