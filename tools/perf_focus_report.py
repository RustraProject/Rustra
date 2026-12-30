"""Reconcile P18.08c focus runs and retain every missed arrival or failure."""

import argparse
import json
from datetime import UTC, datetime
from pathlib import Path

from perf_focus import LANES, WORKERS
from perf_lab import CLIENT, DATABASE, SERVER
from perf_lab_report import series, valid_window, validate_matrix, validate_statements
from perf_report import compare, five, read, require, spread, table
from perf_run import CASES, SQL_CASES, WARM, modes, verify_state


def verify_config(config, phase):
    require(
        config["phase"] == phase
        and config["revision"] == "P18.08c"
        and config["build_profile"] == "release"
        and config["interfaces"] == ["lo"]
        and config["server_cpus"] == sorted(SERVER)
        and config["client_cpus"] == sorted(CLIENT)
        and config["postgres_cpus"] == sorted(DATABASE)
        and config["workers"] == 2
        and config["pool"] == 8
        and config["postgres"] == "17.12"
        and config["mutations"] == "reserved-cte"
        and config["sync"] == "on|on|on|fdatasync"
        and config["wal"] == ("default" if phase == "storage-default" else "separate")
        and config["warmup"] == WARM
        and config["cases"] == {case: list(limits) for case, limits in CASES.items()},
        "same workload, placement and durability",
    )
    if not phase.startswith("storage-"):
        require(
            config["worker_cpus"] == list(WORKERS)
            and config["lane_cpus"] == list(LANES),
            "worker placement",
        )


def latency_row(rows, width, rate, seconds):
    groups = [
        five(rows, "paced", case="hello", clients=width, target=t)
        for t in modes("hello")
    ]
    qualified = [
        valid_window(r, rate * seconds, seconds, include_failures=True)
        for g in groups
        for r in g
    ]
    a, b = groups
    return [
        str(width),
        f"scheduled p99 at {rate}/s",
        spread(a, "p99_us"),
        spread(b, "p99_us"),
        compare(b, a, "p99_us", 10, valid=all(qualified)),
    ]


def storage_table(baseline, candidate):
    groups = []
    for data in (baseline, candidate):
        require(len(data) == 7, "five storage trials")
        group = five(data, "sql", target="framework")
        for r in group:
            verify_state(lambda _, record=r: record["db"], "tx", 1056)
            validate_statements(r["statements"], 1056, batched=True)
            require(r["wal"]["syncs"] > 0 and r["wal"]["sync_ms"] > 0, "durable WAL")
        groups.append(group)
    result = []
    for stage in ("commit", "total"):
        for metric in ("p50_us", "p95_us", "p99_us"):
            result.append(
                [
                    stage,
                    metric,
                    *[
                        spread([r["stages"][stage] for r in group], metric)
                        for group in groups
                    ],
                ]
            )
    for metric in ("wal_bytes", "writes", "write_ms", "syncs", "sync_ms"):
        result.append(
            [
                "WAL",
                metric,
                *[spread([r["wal"] for r in group], metric) for group in groups],
            ]
        )
    return table(["Stage", "Metric", "Default volume", "Separate WAL"], result)


def diagnostics(rows):
    require(len(rows) == 22, "all four-client controls")
    result = []
    for pinned in (False, True):
        for mode in modes("hello"):
            group = five(
                rows, "paced", case="hello", clients=4, pinned=pinned, target=mode
            )
            qualified = sum(valid_window(r, 2000, 10) for r in group)
            result.append(
                [
                    "Fixed workers" if pinned else "Shared CPU set",
                    mode,
                    str(qualified),
                    *[
                        spread(group, k)
                        for k in ("p99_us", "dispatch_p99_us", "roundtrip_p99_us")
                    ],
                ]
            )
    return table(
        [
            "CPU policy",
            "Target",
            "Qualified / 5",
            "Scheduled p99",
            "Dispatch p99",
            "Round trip p99",
        ],
        result,
    )


def missed_windows(paced, slow):
    """Correlate completed statements by UTC window, without adding percentiles."""
    events = [
        (
            round(
                datetime.fromisoformat(r["utc"]).replace(tzinfo=UTC).timestamp()
                * 1_000_000
            ),
            r["duration"],
        )
        for r in slow
        if r["op"] == "COMMIT"
    ]
    rows = []
    for r in paced:
        if r["stable"]:
            continue
        obs = r["observation"]
        waits = obs["activity"]
        commits = [d for t, d in events if obs["start_utc_us"] <= t < obs["end_utc_us"]]
        rows.append(
            [
                str(r["trial"]),
                r["case"],
                r["target"],
                str(r["clients"]),
                str(r["lagged"]),
                str(r["p99_us"]),
                str(r["dispatch_p99_us"]),
                str(r["roundtrip_p99_us"]),
                str(obs["io_stall_us"]["full"]),
                str(obs["wal_delta"]["sync_ms"]),
                str(waits.get("IO/WalSync", 0)),
                str(waits.get("LWLock/WALWrite", 0)),
                str(len(commits)),
                str(max(commits)) if commits else "—",
            ]
        )
    if not rows:
        return ["All measured windows qualified.", ""]
    return table(
        [
            "Trial",
            "Case",
            "Target",
            "Clients",
            "Late",
            "p99",
            "Dispatch p99",
            "Round trip p99",
            "Full I/O stall µs",
            "WAL sync ms",
            "WalSync samples",
            "WALWrite lock samples",
            "Slow commits",
            "Max slow commit ms",
        ],
        rows,
    )


def report(path, *, partial=False):
    runs = {}
    for phase in (
        "storage-default",
        "storage-wal",
        "check",
        "placement",
        "trials",
        "steady",
    ):
        if partial and phase == "steady":
            continue
        rows = (
            read(path / "partial.jsonl")
            if partial and phase == "trials"
            else series(path, phase)
        )
        verify_config(rows[0], phase)
        runs[phase] = rows
    require(len({rows[0]["rustc"] for rows in runs.values()}) == 1, "same compiler")
    validate_matrix(runs["check"], True)
    trials = runs["trials"]
    waits, stats = validate_matrix(trials, False, partial=partial)
    injection = (path / "injection.txt").read_text(encoding="utf-8").splitlines()
    require(
        len(injection) == 5 and all(line.split() == ["0"] * 6 for line in injection),
        "static injection",
    )
    if not partial:
        steady = runs["steady"]
        require(
            len(steady) == 22
            and steady[0]["rate"] == 50
            and steady[0]["seconds"] == 20,
            "steady schedule",
        )
    paced = [r for r in trials if r["kind"] == "paced"]
    windows = [r for r in paced if r["case"] in SQL_CASES]
    out = [
        "# P18.08c · Measured results",
        "",
        "Medians (minimum–maximum) across the reported trials. Times are in microseconds except where indicated. The scheduled p99 includes dispatch lag. See the [runbook](../../performance.md).",
        "",
        f"The recorded matrix contains {len(paced)} windows, {sum(r['count'] for r in paced):,} requests, {sum(r['errors'] for r in paced):,} unexpected failures and {sum(r['stable'] for r in paced)} qualified windows. SQL accounts for {sum(r['count'] for r in windows):,} requests and {sum(r['stable'] for r in windows)} of {len(windows)} SQL windows qualified.",
        "",
        "## Primary plaintext targets",
        "",
    ]
    if partial:
        out[0] += " (partial)"
        out[2:2] = [
            "**Time-limited run.** Four full rounds and a fifth plaintext series at 200/s. Non-plaintext cases have four trials. The 50/s follow-up did not run. These figures cannot establish a full release verdict.",
            "",
        ]
    out += primary_results(trials, None if partial else steady)
    out += [
        "## Four-client placement comparison",
        "",
        "Independent 200/s runs. Dispatch and round-trip percentiles do not add up to total latency.",
        "",
    ]
    out += diagnostics(runs["placement"])
    out += [
        "## Storage comparison",
        "",
        "Each trial has 1,024 measured transactions after 32 warm-up calls. WAL counters include warm-up and background activity.",
        "",
    ]
    out += storage_table(runs["storage-default"], runs["storage-wal"])
    out += matrix_results(path, paced, waits, stats)
    return "\n".join(out).rstrip() + "\n"


def primary_results(trials, steady):
    goals = []
    for width in (1, 4):
        a, b = [
            five(trials, "throughput", target=t, clients=width) for t in modes("hello")
        ]
        require(
            all(
                r["success"] > 0
                and not r["errors"]
                and not r["exit"]
                and r["seconds"] == 5
                and r["success_rps"] == round(r["success"] / 5, 3)
                for r in a + b
            ),
            "throughput",
        )
        goals.append(
            [
                str(width),
                "responses/s",
                spread(a, "success_rps"),
                spread(b, "success_rps"),
                compare(b, a, "success_rps", 5, False),
            ]
        )
        goals.append(latency_row(trials, width, 200, 10))
        if steady is not None:
            goals.append(latency_row(steady, width, 50, 20))
    a, b = [five(trials, "startup", target=t) for t in modes("hello")]
    goals.append(
        [
            "—",
            "idle RSS bytes",
            spread(a, "idle_rss"),
            spread(b, "idle_rss"),
            compare(b, a, "idle_rss", 10),
        ]
    )
    return table(["Clients", "Metric", "Axum", "Rustra", "Change and target"], goals)


def matrix_results(path, paced, waits, stats):
    out = [
        "## Fixed-rate matrix",
        "",
        "Comparisons need five qualified windows for both targets. Unqualified windows are retained.",
        "",
    ]
    results = []
    for case in CASES:
        for target in modes(case):
            for width in (1, 4):
                # validate_matrix has already checked every expected combination.
                group = [
                    r
                    for r in paced
                    if r["case"] == case
                    and r["clients"] == width
                    and r["target"] == target
                ]
                results.append(
                    [
                        case,
                        target,
                        str(width),
                        f"{sum(r['stable'] for r in group)}/{len(group)}",
                        str(sum(r["errors"] for r in group)),
                        *[
                            spread(group, k)
                            for k in (
                                "p50_us",
                                "p95_us",
                                "p99_us",
                                "dispatch_p99_us",
                                "roundtrip_p99_us",
                            )
                        ],
                        str(max(r["lagged"] for r in group)),
                    ]
                )
    out += table(
        [
            "Case",
            "Target",
            "Clients",
            "Qualified",
            "Errors",
            "p50",
            "p95",
            "p99",
            "Dispatch p99",
            "Round trip p99",
            "Max late calls",
        ],
        results,
    )
    out += [
        "## Unqualified windows",
        "",
        "Guest-wide I/O pressure, cluster counters and sampled backend waits can overlap. Slow commits count explicit COMMIT log entries of at least 100 ms ending in the measured interval. Implicit commits can wait for storage without a separate COMMIT entry.",
        "",
    ]
    out += missed_windows(
        paced, json.loads((path / "slow.json").read_text(encoding="utf-8"))
    )
    out += [
        "## PostgreSQL during the matrix",
        "",
        "Counts include preflight and warm-up. WITH covers a guarded reservation, purchase and outbox insert. The 50 ms observer counts active backend samples and polls without active clients separately.",
        "",
    ]
    out += table(
        ["Activity", "Count"],
        [[k, str(n)] for k, n in sorted(waits["activity"].items())],
    )
    out += table(
        ["Cluster counters", "Change"],
        [[k, str(n)] for k, n in waits["wal_delta"].items()],
    )
    out += table(
        ["Operation", "Calls", "Max execution ms"],
        [[k, str(n["calls"]), str(n["max_ms"])] for k, n in sorted(stats.items())],
    )
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    parser.add_argument(
        "--partial",
        action="store_true",
        help="Validate the time-limited four-round archive with a fifth plaintext series",
    )
    args = parser.parse_args()
    print(report(args.path, partial=args.partial), end="")
