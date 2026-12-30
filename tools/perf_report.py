"""Recompute the evidence tables. Missing trials are an error, never a zero."""

import argparse
import json
from pathlib import Path
from statistics import median

from perf_common import OUT
from perf_interleave import BLOCKS, TARGETS, order
from perf_run import CASES, modes, stable
from perf_soak import (
    DEADLINE,
    LANES,
    LIMITS,
    PROFILES,
    RATE,
    WARM,
    WINDOW,
    audit,
    growing,
    idle,
)


def read(path):
    return [json.loads(row) for row in path.read_text(encoding="utf-8").splitlines()]


def require(condition, label):
    if not condition:
        raise ValueError(f"Missing or invalid evidence for {label}")


def five(data, kind, **keys):
    rows = [
        row
        for row in data
        if row["kind"] == kind and all(row[k] == v for k, v in keys.items())
    ]
    require(sorted(r["trial"] for r in rows) == [1, 2, 3, 4, 5], f"{kind} {keys}")
    return rows


def spread(rows, metric, scale=1):
    values = [row[metric] / scale for row in rows]
    return f"{median(values):.3f} ({min(values):.3f}–{max(values):.3f})"


def compare(rows, reference, key, threshold, lower=True, valid=True):
    ref = median(r[key] for r in reference)
    if not valid or not ref:
        return "inconclusive"
    delta = 100 * (median(r[key] for r in rows) - ref) / ref
    passed = delta <= threshold if lower else delta >= -threshold
    return f"{delta:+.2f}% {'pass' if passed else 'miss'}"


def table(header, rows):
    return [
        "| " + " | ".join(items) + " |"
        for items in [header, ["---"] * len(header), *rows]
    ] + [""]


def stability(rows, profile):
    config, base, *rest = rows
    seconds = PROFILES[profile]
    require(
        config["profile"] == profile
        and config["seconds"] == seconds
        and config["limits"] == LIMITS
        and config["clients"] == LANES
        and config["deadline"] == DEADLINE
        and config["rate"] == RATE
        and config["window"] == WINDOW
        and config["warmup"] == WARM
        and base["kind"] == "baseline",
        profile,
    )
    warm, *windows, drain, result = rest
    require(
        result["kind"] == "passed"
        and drain["kind"] == "drain"
        and warm["kind"] == "warm"
        and result["seconds"] == seconds
        and idle(base, base)
        and all(row["kind"] == "window" for row in windows),
        profile,
    )
    require([w["offset"] for w in windows] == list(range(0, seconds, WINDOW)), profile)
    for row in (base, warm, *windows, drain):
        audit(row)
    for w in [warm, *windows]:
        require(
            w["count"] == RATE * WINDOW and not w["errors"] and w["max_lag_ms"] <= 1000,
            profile,
        )
    require(
        not growing(windows)
        and idle(drain, base)
        and drain["drain_ms"] + drain["stop_us"] / 1000 <= 1000 * config["deadline"],
        profile,
    )
    return [
        profile,
        str(seconds),
        str(len(windows)),
        str(sum(w["count"] for w in windows)),
        str(sum(w["errors"] for w in windows)),
        str(max(w["rss"] for w in windows)),
        str(max(w["tasks"] for w in windows)),
        str(max(w["connections"] for w in windows)),
        str(max(w["queue"] for w in windows)),
        str(median(w["p99_us"] for w in windows)),
        str(max(w["p99_us"] for w in windows)),
        str(drain["drain_ms"]),
        str(drain["stop_us"]),
    ]


def body_results(data):
    config = data[0]
    require(
        data[-1]["kind"] == "passed"
        and config["bytes"] == 2**20
        and config["chunk"] == 16384
        and config["seconds"] == 3
        and config["warmup"] == 1
        and len(data) == 62,
        "body comparison",
    )
    results = []
    for case in ("large", "stream"):
        for width in (1, 4):
            groups = [
                five(data, "transfer", clients=width, case=case, target=mode)
                for mode in ("raw", "framework", "coalesced")
            ]
            require(
                all(
                    row["count"] > 0
                    and row["mib_s"] == round(row["count"] / config["seconds"], 3)
                    for group in groups
                    for row in group
                ),
                "successful body transfers",
            )
            results.append(
                [case, str(width), *[spread(group, "mib_s") for group in groups]]
            )
    return table(
        ["Body", "Clients", "Axum", "Rustra", "Rustra with coalesced writes"], results
    )


def control_results(data):
    config, *blocks, end = data
    require(
        config["blocks"] == BLOCKS
        and config["targets"] == list(TARGETS)
        and config["seconds"] == config["warmup"] == 1
        and config["control_tolerance_pct"] == 5
        and end["kind"] == "passed"
        and len(blocks) == 5 * 2 * BLOCKS * len(TARGETS),
        "interleaved series",
    )
    results = []
    records = iter(blocks)
    trials = {width: [] for width in (1, 4)}
    for trial in range(1, 6):
        for width, groups in trials.items():
            totals = {name: 0 for name in TARGETS}
            for block in range(BLOCKS):
                for position, name in enumerate(order(trial, block)):
                    row = next(records)
                    require(
                        row["kind"] == "block"
                        and row["trial"] == trial
                        and row["clients"] == width
                        and row["target"] == name
                        and row["block"] == block
                        and row["position"] == position
                        and row["success"] == row["success_rps"] > 0
                        and row["seconds"] == 1
                        and row["errors"] == row["exit"] == 0,
                        "interleaved block",
                    )
                    totals[name] += row["success"]
            groups.append({name: count / BLOCKS for name, count in totals.items()})
    for width, groups in trials.items():
        drift = sum(abs(g["repeat"] - g["raw"]) > g["raw"] * 0.05 for g in groups)
        results.append(
            [
                str(width),
                *[
                    spread(groups, key)
                    for key in ("raw", "repeat", "before", "framework")
                ],
                str(drift),
            ]
        )
    return table(
        [
            "Clients",
            "Axum A",
            "Axum B",
            "Previous Rustra",
            "New Rustra",
            "Control differences over 5% (of 5)",
        ],
        results,
    )


def report(path):
    data = read(path / "trials.jsonl")
    builds = read(path / "builds.jsonl")
    require(
        data[-1]["kind"] in {"passed", "completed_with_failures"}
        and not data[0]["check"]
        and data[1]["kind"] == "preflight",
        "contracts",
    )
    require(data[0]["rustc"] == builds[0]["rustc"], "same compiler")
    out = [
        "# P18 · Measured results",
        "",
        "Medians with minimum and maximum across five independent runs. Positive deltas mean larger values. The denominators are raw Axum medians. See the [method](../../performance.md).",
        "",
        "## Plaintext targets",
        "",
    ]
    for row in data:
        if row["kind"] == "paced":
            rate, seconds = CASES[row["case"]]
            total = rate * seconds
            expected_success = total * 3 // 4 if row["case"] == "auth" else total
            require(
                row["count"] == total
                and 0 <= row["errors"] <= total
                and expected_success - row["errors"]
                <= row["success"]
                <= min(total - row["errors"], expected_success)
                and row["stable"]
                == stable(
                    total, row["errors"], row["elapsed_s"], seconds, row["lagged"]
                ),
                f"contract or schedule for {row['case']}",
            )
        if row["kind"] == "throughput":
            require(
                row["exit"] == row["errors"] == 0 and row["success"] > 0, "throughput"
            )
    failures = [r for r in data if r["kind"] == "paced" and r["errors"]]
    if failures or any(row["kind"] == "failed" for row in data):
        require(data[-1]["kind"] == "completed_with_failures", "terminal status")
        out += [
            "**Interrupted series.** All original failures remain in the five-trial statistics. Rechecks use fresh databases and are reported separately.",
            "",
        ]
        follow_up = []
        for row in failures:
            keys = ("trial", "target", "case", "clients")
            retries = [
                r
                for r in data
                if r["kind"] == "recheck" and all(r[k] == row[k] for k in keys)
            ]
            require(bool(retries), "failed trial follow-up")
            follow_up.append(
                [
                    *[str(row[k]) for k in keys],
                    str(row["errors"]),
                    str(row["count"]),
                    ", ".join(f"{r['errors']}/{r['count']}" for r in retries),
                ]
            )
        out += table(
            [
                "Trial",
                "Target",
                "Case",
                "Clients",
                "Errors",
                "Scheduled",
                "Recheck errors / count",
            ],
            follow_up,
        )
    goals = []
    comparison = []
    for width in (1, 4):
        for kind, key, limit, label in [
            ("throughput", "success_rps", 5, "Successful responses/s"),
            ("paced", "p99_us", 10, "Scheduled p99 µs"),
        ]:
            raw, fw = [
                five(data, kind, target=m, case="hello", clients=width)
                for m in modes("hello")
            ]
            valid = all(not r["errors"] and r.get("stable", True) for r in raw + fw)
            goals.append(
                [
                    label,
                    str(width),
                    spread(raw, key),
                    spread(fw, key),
                    compare(fw, raw, key, limit, kind == "paced", valid),
                ]
            )
    for mode in modes("hello"):
        startup = five(data, "startup", target=mode)
        times = five(builds, "build", target=mode)
        comparison.append(
            [
                mode,
                spread(startup, "first_us"),
                spread(startup, "stop_us"),
                spread(startup, "idle_rss"),
                str(median(r["size"] for r in startup)),
                spread(times, "clean_s"),
                spread(times, "edited_s"),
            ]
        )
    for source, kind, key, label, threshold in [
        (data, "startup", "idle_rss", "Idle RSS bytes", 10),
        (builds, "build", "clean_s", "Clean build s", 25),
    ]:
        raw, fw = [five(source, kind, target=m) for m in modes("hello")]
        goals.append(
            [
                label,
                "—",
                spread(raw, key),
                spread(fw, key),
                compare(fw, raw, key, threshold),
            ]
        )
    out += table(["Metric", "Clients", "Axum", "Rustra", "Change and target"], goals)
    out += table(
        [
            "Target",
            "First response µs",
            "Shutdown µs",
            "Idle RSS bytes",
            "EXE bytes",
            "Clean s",
            "Edited s",
        ],
        comparison,
    )
    if builds[0].get("include_web"):
        out += [
            "## Build feature control",
            "",
            "Identical hello code. Only the Rustra feature selection differs between the two framework builds. The baseline uses raw Axum.",
            "",
        ]
        out += table(
            ["Selection", "Clean s", "Edited s", "Clean vs Axum"],
            [
                [
                    label,
                    spread(rows, "clean_s"),
                    spread(rows, "edited_s"),
                    compare(rows, five(builds, "build", target="raw"), "clean_s", 25),
                ]
                for mode, label in [("framework", "http"), ("web", "web")]
                for rows in [five(builds, "build", target=mode)]
            ],
        )
    paced = []
    heap = []
    for case, (rate, seconds) in CASES.items():
        for mode in modes(case):
            notes = five(data, "heap", case=case, target=mode)
            heap.append(
                [
                    case,
                    mode,
                    *[
                        spread(notes, k)
                        for k in ("allocations", "reallocations", "bytes")
                    ],
                ]
            )
            for width in (1, 4):
                rows = five(data, "paced", case=case, target=mode, clients=width)
                require(all(r["count"] == rate * seconds for r in rows), f"load {case}")
                paced.append(
                    [
                        case,
                        mode,
                        str(width),
                        str(rate),
                        str(sum(r["count"] for r in rows)),
                        str(sum(r["errors"] for r in rows)),
                        spread(rows, "error_pct"),
                        *[
                            spread(rows, k)
                            for k in (
                                "success_rps",
                                "p50_us",
                                "p95_us",
                                "p99_us",
                                "cpu_pct",
                            )
                        ],
                        spread(rows, "rss", 1024**2),
                        "failed"
                        if any(r["errors"] for r in rows)
                        else "valid"
                        if all(r["stable"] for r in rows)
                        else "inconclusive",
                    ]
                )
    out += [
        "## Fixed-rate inputs",
        "",
        "A policy denial matches its contract but contributes no successful response. CPU is a percentage of one logical CPU. Latencies are microseconds. The trials file includes the exact samples and per-trial missed schedule counts.",
        "",
    ]
    out += table(
        [
            "Case",
            "Target",
            "Clients",
            "Input/s",
            "Total",
            "Errors",
            "Error %",
            "Success/s",
            "p50",
            "p95",
            "p99",
            "CPU %",
            "RSS MiB",
            "Evidence",
        ],
        paced,
    )
    out += ["## Heap operations per request", ""]
    out += table(
        ["Case", "Target", "Allocations", "Reallocations", "Allocated bytes"], heap
    )
    out += ["## Stability", ""]
    out += table(
        [
            "Profile",
            "Seconds",
            "Windows",
            "Requests",
            "Errors",
            "Peak RSS bytes",
            "Tasks",
            "Open",
            "Queue",
            "Median window p99 µs",
            "Worst p99 µs",
            "Drain ms",
            "Stop µs",
        ],
        [stability(read(path / (profile + ".jsonl")), profile) for profile in PROFILES],
    )
    cov = json.loads((path / "coverage.json").read_text(encoding="utf-8"))
    counts = (path / "injection.txt").read_text(encoding="utf-8").splitlines()
    require(
        len(counts) == 5 and all(line.split() == ["0"] * 6 for line in counts),
        "static injection",
    )
    out += [
        "## Quality gates",
        "",
        f"Core library line coverage was {cov['covered']}/{cov['lines']} ({cov['percent']:.2f}%).",
        "Five batches of 100,000 calls each recorded zero additional heap allocations for static injection.",
    ]
    if (path / "transport.jsonl").exists():
        transport = read(path / "transport.jsonl")
        require(transport[-1]["kind"] == "passed", "transport")
        variants = []
        targets = ["raw", "framework", "coalesced"]
        labels = ["Axum", "Rustra", "Rustra with coalesced writes"]
        if "before" in transport[0].get("targets", []):
            targets.insert(1, "before")
            labels.insert(1, "Prior Rustra")
        for width in (1, 4):
            groups = [
                five(transport, "throughput", clients=width, target=m) for m in targets
            ]
            require(
                all(
                    not row["exit"] and not row["errors"]
                    for group in groups
                    for row in group
                ),
                "variant driver",
            )
            variants.append(
                [str(width), *[spread(group, "success_rps") for group in groups]]
            )
        out += [
            "",
            "## Transport experiment",
            "",
            "Five new fresh processes per target and client count, in rotating order. All values are successful responses per second.",
            "",
        ]
        out += table(["Clients", *labels], variants)
        if "before" in targets:
            heap_rows = []
            for mode in ("raw", "before", "framework"):
                samples = five(transport, "heap", target=mode)
                require(all(s["count"] == 128 for s in samples), "allocation sample")
                heap_rows.append(
                    [mode, spread(samples, "allocations"), spread(samples, "bytes")]
                )
            out += table(
                ["Target", "Allocations per request", "Bytes per request"], heap_rows
            )
    if (path / "bodies.jsonl").exists():
        out += [
            "## Large responses",
            "",
            "Validated MiB/s over loopback including client-side payload checks. Each response is 1 MiB. The stream produces 64 frames.",
            "",
        ]
        out += body_results(read(path / "bodies.jsonl"))
    if (path / "interleaved.jsonl").exists():
        out += [
            "## Interleaved throughput diagnostic",
            "",
            "Successes/s across eight one-second blocks per target and trial. Both Axum processes use the same binary. A difference above 5% between them indicates a noisy trial. Keep all trials and the original throughput decision.",
            "",
        ]
        out += control_results(read(path / "interleaved.jsonl"))
    if (path / "control-latency.jsonl").exists():
        extra = read(path / "control-latency.jsonl")
        require(
            extra[-1]["kind"] == "passed"
            and extra[0]["rate"] == 50
            and extra[0]["seconds"] == 20,
            "latency control",
        )
        diagnostics = []
        for label in ("raw", "repeat", "before", "framework"):
            rows = five(extra, "paced", clients=4, target=label)
            require(
                all(
                    r["count"] == r["success"] == 1000 and not r["errors"] for r in rows
                ),
                "latency control responses",
            )
            qualified = sum(
                stable(r["count"], r["errors"], r["elapsed_s"], 20, r["lagged"])
                for r in rows
            )
            diagnostics.append(
                [
                    label,
                    *[
                        spread(rows, key)
                        for key in ("p99_us", "dispatch_p99_us", "roundtrip_p99_us")
                    ],
                    str(qualified),
                ]
            )
        out += [
            "## Four-client latency diagnostic",
            "",
            "Separate 50/s windows with two identical Axum controls (raw and repeat). All times are in µs. Percentiles of individual components do not add up to the total percentile.",
            "",
        ]
        out += table(
            [
                "Target",
                "Scheduled p99",
                "Dispatch p99",
                "Post-dispatch p99",
                "Qualified windows",
            ],
            diagnostics,
        )
    if (path / "steady.jsonl").exists():
        extra = read(path / "steady.jsonl")
        require(
            extra[-1]["kind"] == "passed"
            and extra[0]["rate"] == 50
            and extra[0]["seconds"] == 20,
            "steady",
        )
        diagnostic = []
        for width in (1, 4):
            raw, fw = [
                five(extra, "paced", target=mode, clients=width)
                for mode in modes("hello")
            ]
            valid = all(
                row["count"] == 1000
                and row["success"] == 1000
                and stable(
                    row["count"], row["errors"], row["elapsed_s"], 20, row["lagged"]
                )
                for row in raw + fw
            )
            diagnostic.append(
                [
                    str(width),
                    spread(raw, "p99_us"),
                    spread(fw, "p99_us"),
                    compare(fw, raw, "p99_us", 10, valid=valid),
                ]
            )
        out += [
            "",
            "## Follow-up at 50 inputs per second",
            "",
            "Separate 20-second plaintext windows after the primary schedule missed dispatch deadlines. The 200/s observations above remain part of the record.",
            "",
        ]
        out += table(
            ["Clients", "Axum p99 µs", "Rustra p99 µs", "Change and target"], diagnostic
        )
    if (path / "transport-latency.jsonl").exists():
        trial_data = read(path / "transport-latency.jsonl")
        require(
            trial_data[-1]["kind"] == "passed"
            and trial_data[0]["rate"] == 50
            and trial_data[0]["seconds"] == 20,
            "transport latency",
        )
        trial_rows = []
        for mode in ("raw", "framework", "coalesced"):
            observations = five(trial_data, "paced", clients=4, target=mode)
            qualified = sum(
                row["success"] == 1000
                and stable(
                    row["count"], row["errors"], row["elapsed_s"], 20, row["lagged"]
                )
                for row in observations
            )
            trial_rows.append([mode, spread(observations, "p99_us"), str(qualified)])
        out += ["", "## Transport latency check at four clients and 50 inputs/s", ""]
        out += table(
            ["Target", "Median p99 µs and range", "Qualified windows out of five"],
            trial_rows,
        )
    return "\n".join(out).rstrip() + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("path", nargs="?", type=Path, default=OUT)
    options = parser.parse_args()
    print(report(options.path), end="")
