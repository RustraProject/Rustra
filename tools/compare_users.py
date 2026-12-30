"""Run a controlled build and HTTP comparison in disposable source/target directories."""

import argparse
import json
import os
import platform
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

from postgres import ROOT
from reference_support import EXE, MANIFEST, SUMMER, directory

CASES = {"users-rustra": "directory", "users-axum": "axum", "users-summer": "summer"}


def snapshot(dest):
    names = (
        subprocess.check_output(
            [
                "git",
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                "Cargo.toml",
                "Cargo.lock",
                ".cargo/config.toml",
                "examples",
                "crates",
                "xtask",
                "fixtures/reference",
            ],
            cwd=ROOT,
        )
        .decode()
        .split("\0")
    )
    for name in filter(None, names):
        source = ROOT / name
        if not source.is_file() or source.is_symlink() or source.name.startswith(".env"):
            continue
        target = dest / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)


def loc(files):
    return sum(
        1
        for path in files
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith(("//", "--"))
    )


def measure(name, folder, root, jobs):
    path = root / MANIFEST.parent
    binary = root / "output" / "debug" / (name + EXE)
    env = dict(
        os.environ,
        CARGO_TARGET_DIR=str(root / "output"),
        CARGO_INCREMENTAL="1",
        CARGO_PROFILE_DEV_DEBUG="0",
        CARGO_BUILD_JOBS=str(jobs),
        CARGO_TERM_COLOR="never",
    )
    env.pop("CARGO_BUILD_BUILD_DIR", None)
    env.pop("RUSTC_WRAPPER", None)
    common = list((path / "src").glob("*.rs"))
    manual = list((path / folder / "src").glob("*.rs"))
    if folder == "summer":
        manual.append(path / "axum/src/handlers.rs")
    results = {
        "name": name,
        "shared_rust": loc(common),
        "adapter_rust": loc(manual),
        "shared_sql": loc((path / "migrations").glob("*.sql")),
        "generated_rust": 0,
    }
    args = [
        "cargo",
        "build",
        "--offline",
        "--locked",
        "--manifest-path",
        str(SUMMER if folder == "summer" else MANIFEST),
        "-p",
        name,
    ]

    def build():
        start = time.perf_counter()
        subprocess.run(args, cwd=root, env=env, check=True, timeout=2400)
        return round(time.perf_counter() - start, 3)

    print("Clean build", name, flush=True)
    results["clean_s"] = build()
    baseline, spec = directory(binary)
    results.update(baseline)
    src = path / folder / "src/main.rs"
    original = src.read_text(encoding="utf-8")
    # Equivalent public probe, outside the protected user routes.
    marker = ".layer(middleware::from_fn(core::errors));"
    assert original.count(marker) == 1
    change = 'let router = router.route("/version", axum::routing::get(|| async { "v1" }));'

    def edit(line):
        src.write_text(original.replace(marker, marker + "\n    " + line), encoding="utf-8")

    edit(change)
    results["changed_s"] = build()
    changed, second_spec = directory(binary, version=True)
    assert changed["statuses"] == baseline["statuses"][:-1] + [200, baseline["statuses"][-1]]
    assert changed["errors"] == baseline["errors"] and second_spec == spec
    results["additional_probe"] = 200
    edit(change.replace('|| async { "v1" }', "42"))
    failure = subprocess.run(
        [*args, "--message-format=json"],
        cwd=root,
        env=env,
        timeout=300,
        check=False,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    assert failure.returncode != 0
    diagnostics = [
        d["message"]
        for row in failure.stdout.splitlines()
        if (d := json.loads(row)).get("reason") == "compiler-message"
        and d["message"]["level"] == "error"
    ]
    results["diagnostic"] = [
        {"code": (d.get("code") or {}).get("code"), "message": d["message"]} for d in diagnostics
    ]
    assert any(d["code"] == "E0277" for d in results["diagnostic"]), results["diagnostic"]
    return results, spec


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--jobs", type=int, default=5)
    parser.add_argument("--only", choices=CASES)
    parser.add_argument("--output", type=Path, default=ROOT / "target/p17/comparison.json")
    args = parser.parse_args()
    args.output.parent.mkdir(exist_ok=True, parents=True)
    if not __debug__:
        raise RuntimeError("Run without -O to enable assertions")
    for manifest in (MANIFEST, SUMMER):
        subprocess.run(
            [
                "cargo",
                "fetch",
                "--locked",
                "--manifest-path",
                str(manifest),
                "--target",
                platform_target(),
            ],
            cwd=ROOT,
            check=True,
        )
    report = {
        "toolchain": subprocess.check_output(["rustc", "-V"], text=True).strip(),
        "os": platform.system(),
        "arch": platform.machine(),
        "jobs": args.jobs,
        "profile": "dev, debug=0, incremental=1",
        "development_time": "not measured",
        "results": [],
    }
    reference = None
    for name, folder in CASES.items():
        if args.only and args.only != name:
            continue
        with tempfile.TemporaryDirectory(prefix="rustra-compare-") as work:
            snapshot(Path(work))
            entry, spec = measure(name, folder, Path(work), args.jobs)
            if reference is not None:
                assert reference == (entry["statuses"], entry["errors"], spec)
            reference = (entry["statuses"], entry["errors"], spec)
            report["results"].append(entry)
            args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
            print(json.dumps(entry), flush=True)


def platform_target():
    return next(
        s.split(": ", 1)[1]
        for s in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if s.startswith("host: ")
    )


if __name__ == "__main__":
    main()
