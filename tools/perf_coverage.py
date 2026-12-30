"""Source-based LLVM line coverage for the whole rustra-core library."""

import json
import os
import subprocess
import tempfile
from pathlib import Path

from perf_common import EXE, OUT, ROOT


def coverage():
    sysroot = Path(
        subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    )
    host = next(
        line.split(": ")[1]
        for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if line.startswith("host: ")
    )
    tools = sysroot / "lib/rustlib" / host / "bin"
    with tempfile.TemporaryDirectory() as work:
        base = Path(work)
        env = dict(
            os.environ,
            RUSTFLAGS="-C instrument-coverage",
            LLVM_PROFILE_FILE=str(base / "%m-%p.profraw"),
            CARGO_TARGET_DIR=str(base / "out"),
            CARGO_PROFILE_TEST_DEBUG="0",
        )
        artifacts = subprocess.check_output(
            [
                "cargo",
                "test",
                "--locked",
                "-p",
                "rustra-core",
                "--lib",
                "--tests",
                "--no-run",
                "--message-format=json",
            ],
            env=env,
            cwd=ROOT,
            text=True,
        )
        objects = [
            r["executable"]
            for r in map(json.loads, artifacts.splitlines())
            if r.get("executable") and r["profile"]["test"]
        ]
        for exe in objects:
            subprocess.run([exe], cwd=ROOT, env=env, check=True)
        merged = base / "coverage.profdata"
        subprocess.run(
            [
                tools / ("llvm-profdata" + EXE),
                "merge",
                "-sparse",
                *base.glob("*.profraw"),
                "-o",
                merged,
            ],
            check=True,
        )
        files = sorted((ROOT / "crates/rustra-core/src").rglob("*.rs"))
        command = [
            tools / ("llvm-cov" + EXE),
            "export",
            "--summary-only",
            "-instr-profile",
            merged,
            objects[0],
        ]
        for obj in objects[1:]:
            command.extend(["-object", obj])
        data = json.loads(subprocess.check_output([*command, *files], cwd=ROOT))
        lines = {
            Path(row["filename"]).resolve(): row["summary"]["lines"]
            for row in data["data"][0]["files"]
        }
        if set(lines) != set(files):
            raise RuntimeError(f"Incomplete source inventory: {lines}")
        covered = sum(value["covered"] for value in lines.values())
        total = sum(value["count"] for value in lines.values())
        return {
            "covered": covered,
            "lines": total,
            "percent": covered * 100 / total,
            "files": {f.relative_to(ROOT).as_posix(): lines[f] for f in files},
            "tool": subprocess.check_output(["rustc", "-Vv"], text=True).strip(),
        }


if __name__ == "__main__":
    report = coverage()
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "coverage.json").write_text(
        json.dumps(report, indent=2) + "\n", encoding="utf-8"
    )
    print(report)
    if report["percent"] <= 90:
        raise SystemExit("Core line coverage did not exceed 90%")
