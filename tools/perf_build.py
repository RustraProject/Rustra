"""Build the distinct release processes and measure cold and edited builds."""

import argparse
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from perf_common import BIN, EXE, OUT, ROOT, clock, describe, emit

MANIFEST = Path("fixtures/performance/Cargo.toml")
TARGETS = {"plain": ("raw", "framework"), "api": ("raw", "framework", "p05")}
JOBS = 5


def binary(group, mode, count=False):
    return BIN / (f"{group}-{mode}" + ("-count" if count else "") + EXE)


def command(group, mode, count=False):
    features = [] if group == "api" and mode == "raw" else [mode]
    if count:
        features.append("count")
    return [
        "cargo",
        "build",
        "--release",
        "--locked",
        "--manifest-path",
        str(MANIFEST),
        "-p",
        "perf-" + group,
        "--no-default-features",
    ] + (["--features", ",".join(features)] if features else [])


def build():
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "--manifest-path",
            MANIFEST,
            "-p",
            "perf-injection",
            "-p",
            "perf-driver",
        ],
        cwd=ROOT,
        check=True,
    )
    for group, modes in TARGETS.items():
        for mode in modes:
            for count in (False, True):
                subprocess.run(command(group, mode, count), cwd=ROOT, check=True)
                shutil.copyfile(
                    BIN / ("perf-" + group + EXE), binary(group, mode, count)
                )
                if os.name != "nt":
                    binary(group, mode, count).chmod(0o755)
    with (OUT / "injection.txt").open("w") as log:
        subprocess.run([BIN / ("perf-injection" + EXE)], stdout=log, check=True)


def sources(source):
    # Include path consumers and workspace manifests, excluding artifacts and ignored files.
    from compare_users import snapshot

    snapshot(source)
    base = MANIFEST.parent
    for line in (
        subprocess.check_output(
            [
                "git",
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                base,
            ],
            cwd=ROOT,
        )
        .decode()
        .split("\0")
    ):
        if line and (ROOT / line).is_file() and not (ROOT / line).is_symlink():
            dest = source / line
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / line, dest)


def trial(mode, toml):
    with tempfile.TemporaryDirectory(prefix="rustra-compile-") as work:
        source = Path(work)
        sources(source)
        base = MANIFEST.parent
        output = source / "output"
        if output.exists():
            raise RuntimeError("Cold output directory is not empty")
        env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(output),
            CARGO_INCREMENTAL="1",
            CARGO_BUILD_JOBS=str(JOBS),
            CARGO_NET_OFFLINE="true",
        )
        for key in (
            "RUSTC_WRAPPER",
            "CARGO_BUILD_BUILD_DIR",
            "RUSTC_WORKSPACE_WRAPPER",
        ):
            env.pop(key, None)

        build_mode = mode
        if mode == "web" or (mode == "framework" and toml != "current"):
            # Control for the feature split with the same application and HTTP engine.
            app = source / "examples/hello/Cargo.toml"
            text = app.read_text(encoding="utf-8")
            if text.count('features = ["http"]') != 1:
                raise RuntimeError("Unexpected hello features")
            app.write_text(
                text.replace('features = ["http"]', 'features = ["web"]'),
                encoding="utf-8",
            )
            build_mode = "framework"

        if toml != "current":
            # Resolve only in the disposable snapshot, before either timed command.
            manifest = source / "Cargo.toml"
            text = manifest.read_text(encoding="utf-8")
            default = 'toml = "1"'
            parse = 'toml = { version = "1", default-features = false, features = ["std", "serde", "parse"] }'
            if text.count(default) + text.count(parse) != 1:
                raise RuntimeError("Unknown TOML feature selection")
            text = (
                text.replace(default, parse)
                if toml == "parse"
                else text.replace(parse, default)
            )
            manifest.write_text(text, encoding="utf-8")
            subprocess.run(
                [
                    "cargo",
                    "metadata",
                    "--format-version",
                    "1",
                    "--manifest-path",
                    MANIFEST,
                ],
                env=env,
                cwd=source,
                check=True,
                stdout=subprocess.DEVNULL,
            )
            if output.exists():
                raise RuntimeError("Resolution populated the target directory")

        def timed():
            start = clock()
            subprocess.run(
                command("plain", build_mode),
                cwd=source,
                env=env,
                check=True,
                timeout=1200,
            )
            return round(clock() - start, 4)

        clean = timed()
        path = source / base / "plain/src/main.rs"
        text = path.read_text(encoding="utf-8")
        if text.count("Listening on ") != 1:
            raise RuntimeError("Expected one startup log line")
        path.write_text(
            text.replace("Listening on ", "Now listening on "), encoding="utf-8"
        )
        edited = timed()
        return {"target": mode, "clean_s": clean, "edited_s": edited}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--timings", action="store_true")
    parser.add_argument(
        "--include-web",
        action="store_true",
        help="Also time hello with the full web host",
    )
    parser.add_argument(
        "--toml", choices=["current", "default", "parse"], default="current"
    )
    args = parser.parse_args()
    if args.include_web and (not args.timings or args.toml != "current"):
        parser.error("--include-web requires --timings with the current TOML settings")
    OUT.mkdir(parents=True, exist_ok=True)
    if not args.timings:
        build()
        return
    host = next(
        line.split(": ")[1]
        for line in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if line.startswith("host: ")
    )
    subprocess.run(
        ["cargo", "fetch", "--locked", "--manifest-path", MANIFEST, "--target", host],
        cwd=ROOT,
        check=True,
    )
    name = "builds" if args.toml == "current" else "builds-" + args.toml
    with (OUT / (name + ".jsonl")).open("w", encoding="utf-8") as file:
        emit(
            file,
            kind="configuration",
            jobs=JOBS,
            incremental=True,
            offline=True,
            toml=args.toml,
            include_web=args.include_web,
            **describe(),
        )
        for index in range(5):
            modes = TARGETS["plain"][:: (-1 if index % 2 else 1)]
            if args.include_web:
                modes = [*modes]
                modes.insert(index % 3, "web")
            for mode in modes:
                emit(file, kind="build", trial=index + 1, **trial(mode, args.toml))


if __name__ == "__main__":
    main()
