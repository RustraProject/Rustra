"""P18.09. Run a held-out matrix on one disposable four-vCPU Linux runner."""

import argparse
import os
import shutil
import subprocess
from pathlib import Path
from statistics import median

import perf_lab_host as host
from perf_build import binary, command
from perf_common import BIN, OUT, emit
from perf_lab import fresh_database, isolate, matrix, sql_profile
from perf_report import five, read, require
from perf_run import CASES, WARM, fixed, preflight, steady, throughput

CPUS = ({0, 1}, {2}, {3})
METHODS = ("fdatasync", "open_datasync")
TARGETS = ("raw", "framework", "candidate")


def candidate(source):
    """Only modify the snapshot. The borrow ends before polling the response."""
    start = "    let service = hyper::service::service_fn("
    call = "tower::Service::call(&mut router.clone(), request)"
    require(source.count(start) == source.count(call) == 1, "G07 HTTP dispatch")
    return source.replace(
        start, "    let router = std::cell::RefCell::new(router);\n" + start
    ).replace(call, "tower::Service::call(&mut *router.borrow_mut(), request)")


def build_candidate():
    for group in ("plain", "api"):
        for count in (False, True):
            subprocess.run(command(group, "framework", count), check=True)
            shutil.copy(BIN / ("perf-" + group), binary(group, "candidate", count))


def select_http(rows):
    # The additional round is a screening test, independent of the full matrix.
    # Require a better four-client tail and protect single-client p99 and both RPS.
    for width in (1, 4):
        for kind, key in (("paced", "p99_us"), ("throughput", "success_rps")):
            groups = [five(rows, kind, clients=width, target=t) for t in TARGETS]
            if any(
                r["errors"] or r.get("exit") or not r.get("stable", True)
                for group in groups
                for r in group
            ):
                return "framework"
            raw, base, test = [median(r[key] for r in g) for g in groups]
            if kind == "paced":
                if (
                    test > 1.10 * raw
                    or test > 1.05 * base
                    or (width == 4 and test >= base)
                ):
                    return "framework"
            elif test < 0.95 * max(raw, base):
                return "framework"
    return "candidate"


def select_wal(rows):
    # Screen both commit time and end-to-end writes before the independent run.
    for kind in ("paced", "sql"):
        groups = [five(rows, kind, method=m) for m in METHODS]
        if kind == "paced":
            if not all(r["stable"] and not r["errors"] for g in groups for r in g):
                return METHODS[0]
            values = [median(r["p99_us"] for r in g) for g in groups]
        else:
            values = [
                median(r["stages"]["commit"]["p99_us"] for r in g) for g in groups
            ]
        if values[1] >= values[0]:
            return METHODS[0]
    return METHODS[1]


def dispatch(file):
    preflight("", None, ["hello"])
    for trial in range(1, 6):
        order = TARGETS[trial % 3 :] + TARGETS[: trial % 3]
        for width in (1, 4):
            for target in order:
                keys = {
                    "trial": trial,
                    "case": "hello",
                    "clients": width,
                    "target": target,
                }
                data = throughput(target, "", width, 5)
                emit(file, kind="throughput", **keys, **data)
                require(
                    not data["errors"] and not data["exit"] and data["success"],
                    "driver",
                )
                data = fixed("hello", target, width, "", None, *CASES["hello"])
                emit(file, kind="paced", **keys, **data)
                require(not data["errors"], "HTTP contract")
        print("HTTP comparison", trial, flush=True)


def wal(file, method, trial):
    keys = {"method": method, "trial": trial, "target": "framework"}
    emit(file, kind="sql", **keys, **sql_profile("framework"))
    with fresh_database() as (db, sql):
        data = fixed("write", "framework", 4, db, sql, *CASES["write"])
        emit(file, kind="paced", case="write", clients=4, **keys, **data)
        require(not data["errors"], "write contract")


def inside(phase, method, trial, http):
    config = isolate(*CPUS)
    config.update(
        revision="P18.09",
        phase=phase,
        cases=CASES,
        check=phase == "check",
        dispatch=http,
    )
    if phase != "dispatch":
        with fresh_database() as (_, sql):
            sync = sql(
                "SELECT current_setting('fsync'),current_setting('synchronous_commit'),"
                "current_setting('full_page_writes'),current_setting('wal_sync_method')"
            )
            require(sync == "on|on|on|" + method, "durable WAL")
        config.update(postgres="17.12", sync=sync, pool=8, mutations="reserved-cte")
    if phase == "steady":
        return steady(config)
    name = f"wal-{trial}-{method}" if phase == "wal" else phase
    with (OUT / (name + ".jsonl")).open("x", encoding="utf-8") as file:
        emit(file, kind="configuration", **config, warmup=WARM)
        errors = 0
        if phase == "dispatch":
            dispatch(file)
        elif phase == "wal":
            wal(file, method, trial)
        else:
            errors = matrix(file, phase == "check")
        if errors:
            emit(file, kind="completed_with_failures", errors=errors)
            raise RuntimeError("Matrix response failure")
        emit(file, kind="passed")


def run(name, execute, replace, server, out):
    def stage(phase, method=METHODS[0], trial=0, http="framework"):
        print("Starting", phase, method, trial, http, flush=True)
        execute(
            host.PYTHON,
            "-B",
            "tools/perf_hosted.py",
            phase,
            "--method",
            method,
            "--trial",
            str(trial),
            "--http",
            http,
        )

    def results(label):
        path = label + ".jsonl"
        host.docker("cp", name + ":/results/" + path, str(out / path))
        rows = read(out / path)
        require(rows[-1] == {"kind": "passed"}, label)
        return rows

    replace(host.SERVER, candidate(server))
    stage("build")
    replace(host.SERVER, server)
    execute(
        "sh",
        "-ec",
        "cd /build/release && sha256sum plain-* api-* tx-framework perf-driver > /results/binaries.txt",
    )
    stage("dispatch")
    http = select_http(results("dispatch"))
    profiles = []
    for trial in range(1, 6):
        for method in METHODS[:: 1 if trial % 2 else -1]:
            with host.database(name, execute, cpus="3", sync=method):
                stage("wal", method, trial)
                profiles.extend(results(f"wal-{trial}-{method}"))
    method = select_wal(profiles)
    print("Held-out run:", http, method, flush=True)
    if http == "candidate":
        stage("activate")
    with host.database(name, execute, cpus="3", sync=method) as pg:
        try:
            for phase in ("check", "trials", "steady"):
                stage(phase, method, http=http)
        finally:
            host.capture_slow(pg, out / "slow.json")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "phase",
        choices=[
            "launch",
            "build",
            "activate",
            "dispatch",
            "wal",
            "check",
            "trials",
            "steady",
        ],
    )
    parser.add_argument("--out", type=Path)
    parser.add_argument("--method", choices=METHODS, default=METHODS[0])
    parser.add_argument("--trial", type=int, default=0)
    parser.add_argument("--http", choices=TARGETS[1:], default="framework")
    args = parser.parse_args()
    if args.phase == "launch":
        require(
            args.out and os.sched_getaffinity(0) == set(range(4)),
            "four guest vCPUs and output",
        )
        host.launcher(args.out.resolve(), True, hosted=run)
    elif args.phase == "build":
        build_candidate()
    elif args.phase == "activate":
        for group in ("plain", "api"):
            for count in (False, True):
                shutil.copy(
                    binary(group, "candidate", count), binary(group, "framework", count)
                )
    else:
        inside(args.phase, args.method, args.trial, args.http)


if __name__ == "__main__":
    main()
