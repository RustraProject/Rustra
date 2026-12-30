"""Estimate local throughput drift with two identical control processes."""

import argparse
from contextlib import ExitStack

from perf_common import OUT, describe, emit
from perf_run import (
    WARM,
    check,
    connection,
    drive,
    expected,
    fixed,
    issue,
    preflight,
    process,
)

TARGETS = ("raw", "framework", "before", "repeat")
BLOCKS = 8


def order(trial, block):
    # A balanced Latin square, followed by its reverse. Every target occurs
    # twice in each position and follows every other target equally often.
    row = (0, 1, 3, 2)
    if block >= len(TARGETS):
        row = row[::-1]
    return [TARGETS[(i + trial - 1 + block) % len(TARGETS)] for i in row]


def run_trial(file, trial, width):
    with ExitStack() as stack:
        children = {}
        for label in order(trial, 0):
            mode = "raw" if label == "repeat" else label
            child = stack.enter_context(process("hello", mode, ""))
            children[label] = child
            with connection(child, "hello") as client:
                check(issue(client, "hello", 0), expected("hello", 0))
        for block in range(BLOCKS):
            for position, label in enumerate(order(trial, block)):
                result = drive(children[label], width, 1)
                emit(
                    file,
                    kind="block",
                    trial=trial,
                    clients=width,
                    block=block,
                    position=position,
                    target=label,
                    **result,
                )
                if result["errors"] or result["exit"] or not result["success"]:
                    raise RuntimeError("Throughput control failed")


def latency_control(rate=50, seconds=20, *, config=None, output=None):
    path = output or OUT / "control-latency.jsonl"
    with path.open("x" if output else "w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            targets=TARGETS,
            warmup=WARM,
            rate=rate,
            seconds=seconds,
            **(config or describe()),
        )
        preflight("", None, ["hello"])
        with (
            process("hello", "before", "") as child,
            connection(child, "hello") as client,
        ):
            check(issue(client, "hello", 0), expected("hello", 0))
        for trial in range(1, 6):
            for label in order(trial, 0):
                mode = "raw" if label == "repeat" else label
                result = fixed("hello", mode, 4, "", None, rate, seconds)
                emit(file, kind="paced", trial=trial, clients=4, target=label, **result)
                if result["errors"]:
                    raise RuntimeError("Latency control failed")
            print("Latency control trial", trial, flush=True)
        emit(file, kind="passed")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--latency",
        action="store_true",
        help="Measure dispatch and post-dispatch delays at four clients",
    )
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    if args.latency:
        return latency_control()
    with (OUT / "interleaved.jsonl").open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            targets=TARGETS,
            warmup=1,
            seconds=1,
            blocks=BLOCKS,
            control_tolerance_pct=5,
            **describe(),
        )
        for trial in range(1, 6):
            for width in (1, 4):
                run_trial(file, trial, width)
            print("Control trial", trial, flush=True)
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
