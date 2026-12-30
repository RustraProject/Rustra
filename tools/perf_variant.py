"""Check a single transport hypothesis in a throwaway copy. Never patch the caller's source."""

import argparse
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from perf_build import JOBS, binary, command, sources
from perf_common import EXE, OUT, describe, emit
from perf_run import (
    allocations,
    check,
    connection,
    expected,
    fixed,
    issue,
    process,
    request,
    throughput,
)


def coalesced(bodies=False):
    with tempfile.TemporaryDirectory(prefix="rustra-write-") as work:
        source = Path(work)
        sources(source)
        path = source / "crates/rustra-web/src/server.rs"
        text = path.read_text(encoding="utf-8")
        marker = "http1::Builder::new()"
        if text.count(marker) != 1 or ".writev(" in text:
            raise RuntimeError("Unexpected HTTP transport")
        path.write_text(
            text.replace(marker, marker + ".writev(false)"), encoding="utf-8"
        )
        output = source / "output"
        env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(output),
            CARGO_BUILD_JOBS=str(JOBS),
            CARGO_NET_OFFLINE="true",
        )
        if bodies:
            subprocess.run(
                [
                    "cargo",
                    "build",
                    "--release",
                    "--locked",
                    "--manifest-path",
                    "fixtures/performance/Cargo.toml",
                    "-p",
                    "soak",
                    "--bin",
                    "bodies",
                ],
                cwd=source,
                env=env,
                check=True,
            )
            shutil.copy2(
                output / "release" / ("bodies" + EXE), binary("bodies", "coalesced")
            )
        subprocess.run(command("plain", "framework"), cwd=source, env=env, check=True)
        shutil.copy2(
            output / "release" / ("perf-plain" + EXE), binary("plain", "coalesced")
        )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--latency", action="store_true", help="Recheck the four-client 50/s input"
    )
    parser.add_argument(
        "--reuse", action="store_true", help="Reuse coalesced binaries from perf_bodies"
    )
    parser.add_argument(
        "--previous",
        type=Path,
        help="Archived directory containing both earlier plain-framework binaries",
    )
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    if not args.reuse:
        coalesced()
    name = "transport-latency" if args.latency else "transport"
    targets = ["raw", "framework", "coalesced"]
    if args.previous:
        for count in (False, True):
            src = args.previous / binary("plain", "framework", count).name
            shutil.copy2(src, binary("plain", "before", count))
        targets.append("before")
    with (OUT / (name + ".jsonl")).open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            variant="writev(false)",
            targets=targets,
            rate=50 if args.latency else None,
            seconds=20 if args.latency else 5,
            **describe(),
        )
        for mode in targets:
            with (
                process("hello", mode, "") as child,
                connection(child, "hello") as client,
            ):
                check(issue(client, "hello", 0), expected("hello", 0))
                check(request(client, "GET", "/missing"), (404, b""))
        for index in range(5):
            shift = index % len(targets)
            if args.previous and not args.latency:
                for mode in ("raw", "before", "framework"):
                    with (
                        process("hello", mode, "", True) as child,
                        connection(child, "hello") as client,
                    ):
                        emit(
                            file,
                            kind="heap",
                            trial=index + 1,
                            target=mode,
                            **allocations(child, client, "hello"),
                        )
            for width in (4,) if args.latency else (1, 4):
                for mode in targets[shift:] + targets[:shift]:
                    row = (
                        fixed("hello", mode, width, "", None, 50, 20)
                        if args.latency
                        else throughput(mode, "", width, 5)
                    )
                    emit(
                        file,
                        kind="paced" if args.latency else "throughput",
                        trial=index + 1,
                        target=mode,
                        clients=width,
                        **row,
                    )
                    if row["errors"] or row.get("exit"):
                        raise RuntimeError("Transport validation failed")
        emit(file, kind="passed")


if __name__ == "__main__":
    main()
