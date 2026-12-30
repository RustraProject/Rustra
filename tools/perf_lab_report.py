"""Validate and summarize a complete P18.08 lab directory."""

import argparse
from pathlib import Path
from statistics import median

from perf_lab import CLIENT, DATABASE, SERVER
from perf_report import (
    compare,
    control_results,
    five,
    read,
    require,
    spread,
    stability,
    table,
)
from perf_run import CASES, SQL_CASES, modes, stable, verify_state


def series(path, name):
    rows = read(path / f"{name}.jsonl")
    require(
        rows[0]["kind"] == "configuration"
        and (
            rows[-1]["kind"] == "passed"
            or (name == "trials" and rows[-1]["kind"] == "completed_with_failures")
        )
        and not any(r["kind"] == "failed" for r in rows),
        name,
    )
    if name in {"profile", "wire", "sql", "stream", "check", "trials"}:
        cfg = rows[0]
        require(
            cfg["interfaces"] == ["lo"]
            and cfg["server_cpus"] == sorted(SERVER)
            and cfg["client_cpus"] == sorted(CLIENT)
            and cfg["postgres_cpus"] == sorted(DATABASE)
            and cfg["postgres"] == "17.12"
            and cfg["workers"] == 2,
            "lab configuration",
        )
    return rows


def valid_window(row, count, seconds, *, include_failures=False):
    target = count * 3 // 4 if row.get("case") == "auth" else count
    failures = row["errors"]
    require(
        row["count"] == count
        and target - failures <= row["success"] <= min(count - failures, target)
        and (
            not failures
            or (include_failures and failures == sum(row["faults"].values()))
        )
        and row["stable"]
        == stable(count, failures, row["elapsed_s"], seconds, row["lagged"]),
        "paced response and timing",
    )
    if row.get("case") in SQL_CASES:
        verify_state(lambda _: row["db"], row["case"], count)
    return row["stable"]


def validate_matrix(
    rows, quick, *, partial=False, cpus=(SERVER, CLIENT, DATABASE), sync="fdatasync"
):
    config = rows[0]
    server, client, database = cpus
    require(
        config["kind"] == "configuration"
        and config["server_cpus"] == sorted(server)
        and config["client_cpus"] == sorted(client)
        and config["postgres_cpus"] == sorted(database)
        and config["interfaces"] == ["lo"]
        and config["postgres"] == "17.12"
        and config["workers"] == 2
        and config["check"] == quick
        and config["pool"] == 8
        and config["warmup"] == 2
        and config["cases"] == {case: list(limits) for case, limits in CASES.items()}
        and rows[1] == {"kind": "preflight", "cases": list(CASES)},
        "protocol preflight",
    )
    paced = [r for r in rows if r["kind"] == "paced"]
    expected = {
        (i, case, target, width)
        for i in range(1, 2 if quick else 6)
        for case in CASES
        if not partial or i <= 4 or case == "hello"
        for target in modes(case)
        for width in (1, 4)
    }
    require(
        len(paced) == len(expected)
        and {(r["trial"], r["case"], r["target"], r["clients"]) for r in paced}
        == expected,
        "complete matrix",
    )
    if partial:
        require(
            not quick and not any(r["kind"] in {"passed", "failed"} for r in rows),
            "time-limited run",
        )
        require(rows[-1]["kind"] == "postgres", "closed observer")
    failures = sum(row["errors"] for row in paced)
    require(
        partial
        or rows[-1]
        == (
            {"kind": "completed_with_failures", "errors": failures}
            if failures
            else {"kind": "passed"}
        ),
        "failure ledger",
    )
    for row in paced:
        obs = row["observation"]
        require(
            obs["activity"]
            and obs["end_utc_us"] > obs["start_utc_us"]
            and 0 <= obs["io_stall_us"]["full"] <= obs["io_stall_us"]["some"] + 1000
            and obs["wal_delta"]["sync_ms"] >= 0,
            "window observation",
        )
        rate, seconds = CASES[row["case"]]
        seconds = 1 if quick else seconds
        valid_window(row, rate * seconds, seconds, include_failures=not quick)
    waits, pg = rows[-2:] if partial else rows[-3:-1]
    require(
        waits["kind"] == "waits"
        and waits["sample_interval_ms"] == 50
        and waits["activity"].get("idle", 0) > 0
        and (
            (sync == "fdatasync" and waits["wal_delta"]["syncs"] > 0)
            or (
                sync == "open_datasync"
                and waits["wal_delta"]["writes"] > 0
                and waits["wal_delta"]["write_ms"] > 0
            )
        )
        and pg["kind"] == "postgres",
        "PostgreSQL observation",
    )
    # Four preflight calls per mode. Each trial profiles 16 warm and 128
    # counted calls, then warms and measures both concurrency levels.
    rate, seconds = CASES["tx"]
    calls = 16 + 128 + 2 * rate * (config["warmup"] + (1 if quick else seconds))
    total = len(modes("tx")) * (4 + (1 if quick else 4 if partial else 5) * calls)
    validate_statements(
        pg["statements"],
        total,
        mixed=True,
        batched=config.get("mutations") == "reserved-cte",
    )
    return waits, pg["statements"]


def validate_statements(stats, expected, *, mixed=False, batched=False):
    total = stats["BEGIN"]["calls"]
    require(
        total > 0
        and total == expected
        and stats["COMMIT"]["calls"] * 4 == total * 3
        and stats["ROLLBACK"]["calls"] * 4 == total
        and stats.get("WITH", {}).get("calls", 0) == (total if batched else 0)
        and stats.get("UPDATE", {}).get("calls", 0) == (0 if batched else total)
        and stats.get("INSERT", {}).get("calls", 0)
        == total * ((0 if batched else 2) + int(mixed)),
        "statement totals",
    )


def stage_table(rows):
    results = []
    for key in ("acquire_begin", "mutations", "commit", "rollback", "total"):
        for pct in ("p50_us", "p95_us", "p99_us"):
            a, b = [
                [{"us": r["stages"][key][pct]} for r in five(rows, "sql", target=t)]
                for t in ("before", "framework")
            ]
            base = median(r["us"] for r in a)
            change = 100 * (median(r["us"] for r in b) / base - 1)
            results.append(
                [key, pct, spread(a, "us"), spread(b, "us"), f"{change:+.2f}%"]
            )
    return table(["Stage", "Metric", "Before", "Current", "Change"], results)


def performance(path, *, partial=False):
    trials = read(path / "partial.jsonl") if partial else series(path, "trials")
    check = series(path, "check")
    waits, stats = validate_matrix(trials, False, partial=partial)
    validate_matrix(check, True)
    injection = (path / "injection.txt").read_text(encoding="utf-8").splitlines()
    require(
        len(injection) == 5 and all(line.split() == ["0"] * 6 for line in injection),
        "static injection",
    )
    rates = [(trials, 200, 10)]
    if not partial or (path / "steady.jsonl").exists():
        steady = series(path, "steady")
        require(
            steady[0]["rate"] == 50
            and steady[0]["seconds"] == 20
            and len(steady) == 22,
            "steady series",
        )
        rates.append((steady, 50, 20))
    profile = series(path, "profile")
    stream = series(path, "stream")
    wire = series(path, "wire")
    sql = series(path, "sql")
    require(
        all(
            d[0]["rustc"] == trials[0]["rustc"]
            for d in (profile, stream, wire, sql, check)
        ),
        "toolchain",
    )
    out = [
        "# P18.08 · Isolated Linux measurements",
        "",
        "Values are medians (minimum–maximum) across five trials unless indicated. Times are microseconds. See the [protocol](../../performance.md).",
        "",
        "## Plaintext HTTP",
        "",
    ]
    if partial:
        out[0] += " (partial)"
        out[4:4] = [
            "**Incomplete run.** The time limit ended the matrix after four rounds and the fifth plaintext measurement. Other workloads have four trials. They cannot establish a five-trial comparison. The two-hour stability run is missing.",
            "",
        ]
    batched = trials[0].get("mutations") == "reserved-cte"
    require(
        all(
            d[0].get("revision") == trials[0].get("revision")
            for d in (sql, wire, profile, stream, check)
        ),
        "measurement revision",
    )
    if batched:
        out[4:4] = [
            "The previous listener uses Tower and the previous transaction uses three separate mutations. Both listeners request TCP_NODELAY. All matrix targets use the guarded write CTE.",
            "",
        ]
    for r in profile[1:-1]:
        require(
            r["kind"] == "profile"
            and r["requests"] == 1024
            and 0 < sum(item["ir"] for item in r["self"]) <= r["ir"],
            "instruction samples",
        )
    if (path / "interrupted.jsonl").exists():
        interrupted = read(path / "interrupted.jsonl")
        require(interrupted[-1]["kind"] == "failed", "interrupted attempt")
        windows = [r for r in interrupted if r["kind"] == "paced"]
        out[4:4] = [
            f"An earlier attempt stopped after {len(windows)} windows with an unexpected error count of {sum(r['errors'] for r in windows)}. See [retained records](interrupted.jsonl). The separate run below starts at trial one.",
            "",
        ]
    goals = []
    for width in (1, 4):
        a, b = [
            five(trials, "throughput", target=t, clients=width) for t in modes("hello")
        ]
        require(
            all(
                r["success"] > 0
                and r["seconds"] == 5
                and not r["exit"]
                and not r["errors"]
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
        for data, rate, seconds in rates:
            a, b = [
                five(data, "paced", target=t, clients=width, case="hello")
                for t in modes("hello")
            ]
            valid = [
                valid_window(
                    r, rate * seconds, seconds, include_failures=data is trials
                )
                for r in a + b
            ]
            goals.append(
                [
                    str(width),
                    f"scheduled p99 at {rate}/s",
                    spread(a, "p99_us"),
                    spread(b, "p99_us"),
                    compare(b, a, "p99_us", 10, valid=all(valid)),
                ]
            )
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
    out += table(["Clients", "Metric", "Axum", "Rustra", "Change and target"], goals)
    out += [
        "## Interleaved throughput control",
        "",
        "The same Axum binary runs twice per trial. Each trial averages eight rotating blocks.",
        "",
    ]
    out += control_results(series(path, "interleaved"))
    if batched and not partial:
        controls = series(path, "latency")
        require(
            (controls[0]["rate"], controls[0]["seconds"]) == CASES["hello"]
            and controls[0]["warmup"] == 2
            and len(controls) == 22
            and controls[0]["rustc"] == trials[0]["rustc"]
            and controls[0]["client_cpus"] == sorted(CLIENT)
            and controls[0]["server_cpus"] == sorted(SERVER),
            "four-client diagnostic",
        )
        diagnostics = []
        for label in ("raw", "repeat", "before", "framework"):
            group = five(controls, "paced", target=label, clients=4)
            valid = [valid_window(r, 2000, 10) for r in group]
            diagnostics.append(
                [
                    label,
                    str(sum(valid)),
                    *[
                        spread(group, key)
                        for key in ("p99_us", "dispatch_p99_us", "roundtrip_p99_us")
                    ],
                ]
            )
        out += [
            "## Four-client latency diagnostic",
            "",
            "Separate 200/s runs with two processes using the same Axum binary (raw and repeat). These are independent diagnostics. The original matrix above determines the comparison.",
            "",
        ]
        out += table(
            [
                "Target",
                "Qualified / 5",
                "Scheduled p99",
                "Dispatch p99",
                "Round trip p99",
            ],
            diagnostics,
        )
    out += [
        "## Dynamic instructions per request",
        "",
        "Callgrind after warm-up over 1,024 requests per process. Instruction counts exclude kernel work.",
        "",
    ]
    out += table(
        ["Target", "Instructions/request"],
        [
            [t, spread(five(profile, "profile", target=t), "ir", 1024)]
            for t in ("raw", "before", "direct", "framework")
        ],
    )
    out += [
        "Static injection had zero extra allocations in all five batches. Instrumented plaintext processes measured the following per request.",
        "",
    ]
    heap = []
    for mode in modes("hello"):
        group = five(trials, "heap", case="hello", target=mode)
        require(all(r["count"] == 128 for r in group), "allocation counts")
        heap.append(
            [
                mode,
                *[
                    spread(group, field)
                    for field in ("allocations", "reallocations", "bytes")
                ],
            ]
        )
    out += table(["Target", "Allocations", "Reallocations", "Allocated bytes"], heap)
    out += [
        "## Small streamed frames",
        "",
        "Five frames per response, 256 measured responses per trial. Counts above 20 ms are summed over 5,120 gaps.",
        "",
    ]
    streams = []
    for t in ("raw", "before", "framework"):
        g = five(stream, "stream", target=t)
        require(
            all(r["count"] == 256 and 0 <= r["over_20ms"] <= 1024 for r in g), "stream"
        )
        streams.append(
            [
                t,
                *[
                    spread([r[key] for r in g], pct)
                    for key, pct in [
                        ("gaps", "p99_us"),
                        ("complete", "p50_us"),
                        ("complete", "p99_us"),
                    ]
                ],
                str(sum(r["over_20ms"] for r in g)),
            ]
        )
    out += table(
        ["Target", "Gap p99", "Completion p50", "Completion p99", "Gaps over 20 ms"],
        streams,
    )
    out += [
        "## PostgreSQL stage timings",
        "",
        "Acquisition includes pool checks and transaction setup. The mutations cover order, inventory and outbox. Commit and rollback include the final response. Each trial includes 1,024 measured transactions after 32 warm-up calls.",
        "",
    ]
    out += stage_table(sql)
    counts = []
    for t in ("before", "framework"):
        sent = five(wire, "wire", target=t)
        stages = five(sql, "sql", target=t)
        for r in stages:
            validate_statements(
                r["statements"],
                1056,
                batched=t == "framework" and sql[0].get("mutations") == "reserved-cte",
            )
        for r in sent + stages:
            verify_state(lambda _, row=r: row["db"], "tx", 1056)
        counts.append(
            [
                t,
                spread([{"sends": sum(r["calls"].values())} for r in sent], "sends"),
                *[
                    spread([r["wal"] for r in stages], k)
                    for k in ("writes", "syncs", "sync_ms")
                ],
            ]
        )
    out += [
        "Syscalls are counted separately from stage timings. WAL counters include warm-up and background writes.",
        "",
    ]
    out += table(
        ["Target", "Socket writes", "WAL writes", "WAL syncs", "WAL sync ms"], counts
    )
    out += [
        "## Database during the fixed-rate matrix",
        "",
        "The 50 ms observer counts active backends by wait event and records idle once per empty poll. Samples include setup and warm-up. These counts do not measure durations. "
        + (
            "WITH counts reservations with an order and an outbox event. INSERT counts notes."
            if batched
            else "INSERT includes notes, orders and outbox."
        ),
        "",
    ]
    out += table(
        ["Activity", "Samples"],
        [[k, str(v)] for k, v in sorted(waits["activity"].items())],
    )
    out += table(
        ["Operation", "Calls", "Total execution ms", "Max execution ms"],
        [
            [k, str(v["calls"]), str(v["total_ms"]), str(v["max_ms"])]
            for k, v in sorted(stats.items())
        ],
    )
    out += table(
        ["Cluster WAL / checkpoint metric", "Delta"],
        [[k, str(v)] for k, v in waits["wal_delta"].items()],
    )
    rows = []
    for case, (rate, seconds) in CASES.items():
        for mode in modes(case):
            for width in (1, 4):
                group = [
                    r
                    for r in trials
                    if r["kind"] == "paced"
                    and (r["case"], r["target"], r["clients"]) == (case, mode, width)
                ]
                valid = [
                    valid_window(r, rate * seconds, seconds, include_failures=True)
                    for r in group
                ]
                rows.append(
                    [
                        case,
                        mode,
                        str(width),
                        f"{sum(valid)}/{len(group)}",
                        str(sum(r["errors"] for r in group)),
                        *[
                            spread(group, key)
                            for key in (
                                "p50_us",
                                "p95_us",
                                "p99_us",
                                "dispatch_p99_us",
                                "roundtrip_p99_us",
                                "cpu_pct",
                                "rss",
                            )
                        ],
                    ]
                )
    out += [
        "## Fixed-rate matrix",
        "",
        "A comparison needs five qualified windows for both targets. Dispatch and round-trip percentiles are separate measurements. All rows require zero unexpected errors.",
        "",
    ]
    out += table(
        [
            "Case",
            "Target",
            "Clients",
            "Qualified / recorded",
            "Errors",
            "p50",
            "p95",
            "p99",
            "Dispatch p99",
            "Round trip p99",
            "CPU %",
            "RSS bytes",
        ],
        rows,
    )
    out += [
        "## Slowest SQL windows",
        "",
        "Ten largest scheduled p99 values. Each observation spans the measured client loop including its 30 ms lead-in. Linux I/O pressure is guest-wide. Cluster WAL counters can lag the client interval. Wait counts sample active backends every 50 ms.",
        "",
    ]
    slow = sorted(
        (r for r in trials if r["kind"] == "paced" and r["case"] in SQL_CASES),
        key=lambda r: r["p99_us"],
        reverse=True,
    )
    windows = []
    for r in slow[:10]:
        obs = r["observation"]
        events = obs["activity"]
        windows.append(
            [
                str(r[k])
                for k in (
                    "trial",
                    "case",
                    "target",
                    "clients",
                    "p99_us",
                    "dispatch_p99_us",
                    "roundtrip_p99_us",
                )
            ]
            + [
                str(obs["io_stall_us"]["full"]),
                str(obs["wal_delta"]["sync_ms"]),
                str(events.get("IO/WalSync", 0)),
                str(sum(n for k, n in events.items() if k.startswith("Lock/"))),
            ]
        )
    out += table(
        [
            "Trial",
            "Case",
            "Target",
            "Clients",
            "p99",
            "Dispatch p99",
            "Round trip p99",
            "Full I/O stall µs",
            "WAL sync ms",
            "WalSync samples",
            "Lock samples",
        ],
        windows,
    )
    bodies = series(path, "large")
    require(
        bodies[0]["bytes"] == 1048576
        and bodies[0]["seconds"] == 3
        and bodies[0]["warmup"] == 1
        and bodies[0]["chunk"] == 16384
        and len(bodies) == 62,
        "payload configuration",
    )
    transfers = []
    for case in ("large", "stream"):
        for width in (1, 4):
            groups = [
                five(bodies, "transfer", case=case, clients=width, target=t)
                for t in ("raw", "before", "framework")
            ]
            require(
                all(
                    r["count"] > 0 and r["mib_s"] == round(r["count"] / 3, 3)
                    for group in groups
                    for r in group
                ),
                "body validation",
            )
            transfers.append(
                [case, str(width), *[spread(group, "mib_s") for group in groups]]
            )
    out += ["## Large responses in MiB/s", ""]
    out += table(["Payload", "Clients", "Axum", "Before", "Current"], transfers)
    return out


def report(path, *, partial=False):
    out = performance(path, partial=partial)
    profiles = ["smoke", "long"]
    if partial:
        if not (path / "smoke.jsonl").exists():
            return "\n".join(out).rstrip() + "\n"
        profiles = ["smoke"]
    out += ["## Stability", ""]
    out += table(
        [
            "Profile",
            "Seconds",
            "Windows",
            "Calls",
            "Errors",
            "Peak RSS bytes",
            "Tasks",
            "Open",
            "Queue",
            "Median window p99",
            "Worst p99",
            "Drain ms",
            "Stop µs",
        ],
        [stability(series(path, name), name) for name in profiles],
    )
    return "\n".join(out).rstrip() + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("path", type=Path)
    parser.add_argument(
        "--partial",
        action="store_true",
        help="Read the time-limited four-round matrix plus the fifth plaintext trial. No release verdict.",
    )
    args = parser.parse_args()
    print(report(args.path, partial=args.partial), end="")
