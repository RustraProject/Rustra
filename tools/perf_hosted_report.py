"""Recompute the selection and independent outcomes from a P18.09 archive."""

import argparse
import re
from pathlib import Path

from perf_focus_report import matrix_results, primary_results
from perf_hosted import CPUS, METHODS, TARGETS, select_http, select_wal
from perf_lab_report import valid_window, validate_matrix, validate_statements
from perf_report import five, read, require, spread, table
from perf_run import CASES, SQL_CASES, WARM, modes, verify_state


def records(path, phase, *, method=None, trial=None, dispatch="framework"):
    name = f"wal-{trial}-{method}" if phase == "wal" else phase
    rows = read(path / (name + ".jsonl"))
    cfg = rows[0]
    server, client, database = CPUS
    require(
        cfg["kind"] == "configuration"
        and cfg["revision"] == "P18.09"
        and cfg["phase"] == phase
        and cfg["dispatch"] == dispatch
        and cfg["check"] == (phase == "check")
        and cfg["interfaces"] == ["lo"]
        and cfg["server_cpus"] == sorted(server)
        and cfg["client_cpus"] == sorted(client)
        and cfg["postgres_cpus"] == sorted(database)
        and cfg["logical"] == 4
        and cfg["build_profile"] == "release"
        and cfg["workers"] == 2
        and not cfg["logging"]
        and cfg["warmup"] == WARM
        and cfg["cases"] == {case: list(limits) for case, limits in CASES.items()}
        and rows[-1] == {"kind": "passed"},
        name,
    )
    if phase != "dispatch":
        require(
            method in METHODS
            and cfg["sync"] == "on|on|on|" + method
            and cfg["postgres"] == "17.12"
            and cfg["pool"] == 8
            and cfg["mutations"] == "reserved-cte",
            "PostgreSQL settings",
        )
    return rows


def http_screen(rows):
    require(len(rows) == 62, "HTTP screening size")
    results = []
    for width in (1, 4):
        for target in TARGETS:
            keys = {"case": "hello", "target": target, "clients": width}
            timed = five(rows, "paced", **keys)
            busy = five(rows, "throughput", **keys)
            qualified = sum(valid_window(r, 2000, 10) for r in timed)
            require(
                all(
                    r["success"] > 0
                    and not r["exit"]
                    and not r["errors"]
                    and r["seconds"] == 5
                    and r["success_rps"] == round(r["success"] / 5, 3)
                    for r in busy
                ),
                "screening throughput",
            )
            results.append(
                [
                    str(width),
                    target,
                    str(qualified),
                    spread(busy, "success_rps"),
                    *[
                        spread(timed, k)
                        for k in ("p99_us", "dispatch_p99_us", "roundtrip_p99_us")
                    ],
                ]
            )
    return table(
        [
            "Clients",
            "Dispatch",
            "Qualified / 5",
            "Responses/s",
            "p99",
            "Dispatch lag p99",
            "Round trip p99",
        ],
        results,
    )


def wal_screen(rows):
    results = []
    for method in METHODS:
        sql = five(rows, "sql", method=method)
        writes = five(rows, "paced", method=method, case="write", clients=4)
        qualified = sum(valid_window(r, 1008, 42) for r in writes)
        for record in sql:
            verify_state(lambda _, r=record: r["db"], "tx", 1056)
            validate_statements(record["statements"], 1056, batched=True)
            wal = record["wal"]
            require(
                wal["writes"] > 0
                and wal["write_ms"] > 0
                and (
                    method == "open_datasync"
                    or (wal["syncs"] > 0 and wal["sync_ms"] > 0)
                ),
                "WAL activity",
            )
        results.append(
            [
                method,
                str(qualified),
                spread(writes, "p99_us"),
                *[
                    spread([r["stages"][k] for r in sql], "p99_us")
                    for k in ("commit", "rollback", "total")
                ],
                *[spread([r["wal"] for r in sql], k) for k in ("write_ms", "sync_ms")],
            ]
        )
    return table(
        [
            "Method",
            "Qualified / 5",
            "HTTP write p99",
            "Commit p99",
            "Rollback p99",
            "Transaction p99",
            "WAL write ms",
            "WAL sync ms",
        ],
        results,
    )


def verify_build(path):
    injection = (path / "injection.txt").read_text(encoding="utf-8").splitlines()
    require(
        len(injection) == 5 and all(line.split() == ["0"] * 6 for line in injection),
        "static injection",
    )
    lines = (path / "binaries.txt").read_text(encoding="utf-8").splitlines()
    require(
        all(re.fullmatch(r"[a-f0-9]{64}  [a-z0-9-]+", line) for line in lines),
        "binary digests",
    )
    binaries = {line.split()[1]: line.split()[0] for line in lines}
    expected = {
        f"{group}-{target}{suffix}"
        for group in ("plain", "api")
        for target in (TARGETS if group == "plain" else (*TARGETS, "p05"))
        for suffix in ("", "-count")
    } | {"tx-framework", "perf-driver"}
    require(
        len(lines) == len(expected)
        and binaries.keys() == expected
        and binaries["plain-candidate"] != binaries["plain-framework"],
        "release executable set",
    )


def report(path):
    verify_build(path)
    screen = records(path, "dispatch")
    http = http_screen(screen)
    chosen = select_http(screen)
    profiles = []
    configs = [screen[0]]
    for trial in range(1, 6):
        for method in METHODS:
            cfg, profile, write, _ = records(path, "wal", method=method, trial=trial)
            configs.append(cfg)
            require(
                all(
                    r["method"] == method
                    and r["trial"] == trial
                    and r["target"] == "framework"
                    for r in (profile, write)
                ),
                "matched WAL trial",
            )
            profiles.extend([profile, write])
    wal = wal_screen(profiles)
    method = select_wal(profiles)
    check, trials, steady = [
        records(path, phase, method=method, dispatch=chosen)
        for phase in ("check", "trials", "steady")
    ]
    configs.extend([check[0], trials[0], steady[0]])
    for field in ("rustc", "cargo", "kernel", "python", "psutil", "ram"):
        require(len({c[field] for c in configs}) == 1, "same " + field)
    validate_matrix(check, True, cpus=CPUS, sync=method)
    waits, stats = validate_matrix(trials, False, cpus=CPUS, sync=method)
    require(
        len(steady) == 22 and steady[0]["rate"] == 50 and steady[0]["seconds"] == 20,
        "diagnostic schedule",
    )
    for case in CASES:
        for target in modes(case):
            heap = five(trials, "heap", case=case, target=target)
            require(all(r["count"] == 128 for r in heap), "allocation probes")
    paced = [r for r in trials if r["kind"] == "paced"]
    windows = [r for r in paced if r["case"] in SQL_CASES]
    out = [
        "# P18.09 · Measured results",
        "",
        "Five-trial medians with minimum and maximum. Times are in microseconds except where indicated. Scheduled p99 includes dispatch lag. Percentiles of separate components cannot be added.",
        "",
        f"The independent matrix recorded {sum(r['count'] for r in paced):,} requests, {sum(r['errors'] for r in paced):,} unexpected errors and {sum(r['stable'] for r in paced)}/{len(paced)} qualified windows. PostgreSQL accounted for {sum(r['count'] for r in windows):,} requests and {sum(r['stable'] for r in windows)}/{len(windows)} qualified windows.",
        "",
        f"## Independent matrix with {chosen} and {method}",
        "",
        "The 200/s schedule is primary. The 50/s series is a separate diagnostic.",
        "",
        *primary_results(trials, steady),
        "## Dispatch screening at 200/s",
        "",
        "Raw is Axum. Framework is the G07 listener. Candidate borrows the connection router during synchronous dispatch.",
        "",
        *http,
        "## Durable WAL screening",
        "",
        "Each fresh cluster ran 32 warm-up and 1,024 measured transactions plus an independent four-client write window. Cluster counters for the transaction profile include warm-up. With open_datasync, synchronization is part of the write.",
        "",
        *wal,
        *matrix_results(path, paced, waits, stats),
    ]
    return "\n".join(out).rstrip() + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    print(report(parser.parse_args().path), end="")
