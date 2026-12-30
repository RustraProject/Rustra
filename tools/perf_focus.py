"""P18.08c lab. Run through perf_lab_host.py with a dedicated WAL directory."""

import argparse
import os
from pathlib import Path

from perf_common import OUT, emit
from perf_lab import CLIENT, SERVER, fresh_database, isolate, matrix, sql_profile
from perf_run import CASES, WARM, fixed, modes, preflight, steady

WORKERS = (2, 4)
LANES = (6, 8, 7, 9)


def placement(enabled):
    if not enabled:
        os.environ.pop("RUSTRA_PERF_WORKER_CPUS", None)
        os.environ.pop("RUSTRA_PERF_CLIENT_CPUS", None)
        return
    if not set(WORKERS) <= SERVER or set(LANES) != CLIENT:
        raise RuntimeError("Incorrect CPU sets")
    groups = [
        Path(f"/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list")
        .read_text()
        .strip()
        for cpu in (*WORKERS, *LANES[:2])
    ]
    if len(set(groups)) != len(groups):
        raise RuntimeError(
            "Expected distinct guest cores for each worker and first two clients"
        )
    os.environ["RUSTRA_PERF_WORKER_CPUS"] = ",".join(map(str, WORKERS))
    os.environ["RUSTRA_PERF_CLIENT_CPUS"] = ",".join(map(str, LANES))


def comparison(file):
    # Alternate ordinary and pinned placement on the same pair of release binaries.
    rate, seconds = CASES["hello"]
    preflight("", None, ["hello"])
    for trial in range(1, 6):
        order = 1 if trial % 2 else -1
        for pinned in (False, True)[::order]:
            placement(pinned)
            for target in modes("hello")[::order]:
                data = fixed("hello", target, 4, "", None, rate, seconds)
                emit(
                    file,
                    kind="paced",
                    trial=trial,
                    case="hello",
                    target=target,
                    clients=4,
                    pinned=pinned,
                    **data,
                )
                if data["errors"]:
                    raise RuntimeError(
                        "Unexpected response during placement comparison"
                    )
        print("Placement comparison", trial, flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "phase",
        choices=[
            "storage-default",
            "storage-wal",
            "check",
            "placement",
            "trials",
            "steady",
        ],
    )
    phase = parser.parse_args().phase
    path = OUT / (phase + ".jsonl")
    if path.exists():
        parser.error("Use a new output directory")
    config = isolate()
    with fresh_database() as (_, sql):
        sync = sql(
            "SELECT current_setting('fsync'),current_setting('synchronous_commit'),current_setting('full_page_writes'),current_setting('wal_sync_method')"
        )
        if sync != "on|on|on|fdatasync":
            raise RuntimeError("Expected durable PostgreSQL settings")
    config.update(
        revision="P18.08c",
        phase=phase,
        mutations="reserved-cte",
        postgres="17.12",
        pool=8,
        sync=sync,
        cases=CASES,
        wal="default" if phase == "storage-default" else "separate",
        check=phase == "check",
    )
    pinned = phase in {"check", "trials", "steady"}
    placement(pinned)
    if pinned or phase == "placement":
        config.update(worker_cpus=WORKERS, lane_cpus=LANES)
    if phase == "steady":
        return steady(config)
    errors = 0
    with path.open("x", encoding="utf-8") as file:
        emit(file, kind="configuration", **config, warmup=WARM)
        try:
            if phase.startswith("storage-"):
                for trial in range(1, 6):
                    emit(
                        file,
                        kind="sql",
                        target="framework",
                        trial=trial,
                        **sql_profile("framework"),
                    )
            elif phase == "placement":
                comparison(file)
            else:
                errors = matrix(file, phase == "check")
        except Exception as error:
            emit(file, kind="failed", error=type(error).__name__)
            raise
        if errors:
            emit(file, kind="completed_with_failures", errors=errors)
            raise SystemExit(f"Unexpected responses: {errors}")
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
