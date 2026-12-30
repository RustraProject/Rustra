"""Reproduce the P18.08 lab in disposable Docker containers. Only --wal-root binds storage."""

import argparse
import json
import os
import re
import secrets
import shutil
import subprocess
import tempfile
from contextlib import ExitStack, contextmanager
from pathlib import Path

from perf_build import sources
from perf_common import ROOT

IMAGE = "rust:1.98.1-slim-trixie"
MANIFEST = "fixtures/performance/Cargo.toml"
SERVER = Path("crates/rustra-web/src/server.rs")
WORKLOAD = Path("fixtures/performance/api/src/database/workload.rs")
CONTROL = Path("fixtures/performance/controls/three_statements.rs")
PYTHON = "/venv/bin/python"
SETUP = """set -eu
sed -i s,http:,https:,g /etc/apt/sources.list.d/debian.sources
apt-get update
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
python3 python3-venv postgresql-client-17 strace valgrind
python3 -m venv /venv
/venv/bin/pip install --only-binary=:all: -r tools/perf-requirements.txt
cargo fetch --locked --target x86_64-unknown-linux-gnu --manifest-path fixtures/performance/Cargo.toml
mkdir /results
"""


def clone_per_request(server):
    """Reconstruct G07 before building the historical controls."""
    cell = "    let router = std::cell::RefCell::new(router);\n"
    call = "tower::Service::call(&mut *router.borrow_mut(), request)"
    if server.count(cell) != 1 or server.count(call) != 1:
        raise ValueError("Revisit P18.09 HTTP dispatch")
    return server.replace(cell, "").replace(
        call, "tower::Service::call(&mut router.clone(), request)"
    )


def variants(server, workload):
    # Rebuild the previous release paths only inside the disposable snapshot.
    if (
        server.count("stream.set_nodelay(true)") != 1
        or "WITH reserved AS" not in workload
    ):
        raise ValueError("Revisit P18.08 comparison sources")
    start = server.index("    // Router<()> is always ready.")
    end = server.index("    {\n        let response = http1::Builder", start)
    old = (
        server[:start].replace(
            "use hyper_util::rt::{TokioIo, TokioTimer};",
            "use hyper_util::{rt::{TokioIo, TokioTimer},service::TowerToHyperService};",
        )
        + """    let router = tower::ServiceBuilder::new()
        .layer(axum::Extension(axum::extract::ConnectInfo(peer)))
        .service(router);
    let service = TowerToHyperService::new(router);
"""
        + server[end:]
    )
    direct = server.replace(
        "tower::Service::call(&mut router.clone(), request)",
        "tower::ServiceExt::oneshot(router.clone(), request)",
    )
    if direct == server:
        raise ValueError("Missing direct dispatch")
    return old, direct, (ROOT / CONTROL).read_text(encoding="utf-8")


def docker(*args, **kwargs):
    return subprocess.run(["docker", *args], check=True, **kwargs)


@contextmanager
def database(name, execute, wal_root=None, *, cpus="0-1,10-11", sync="fdatasync"):
    """Own only a disposable cluster and an optional newly allocated WAL directory."""
    if sync not in {"fdatasync", "open_datasync"}:
        raise ValueError("Unsupported WAL method")
    pg = name + "-pg"
    env = dict(os.environ, POSTGRES_PASSWORD=secrets.token_hex(24))
    with ExitStack() as stack:
        mount = []
        if wal_root is not None:
            base = Path(wal_root).resolve(strict=True)
            if not base.is_dir() or "," in str(base):
                raise ValueError(
                    "Expected an existing directory suitable for a Docker bind mount"
                )
            work = stack.enter_context(
                tempfile.TemporaryDirectory(prefix="rustra-wal-", dir=base)
            )
            location = Path(work).resolve(strict=True)
            if location.parent != base or not location.name.startswith("rustra-wal-"):
                raise RuntimeError("Unexpected temporary directory")
            mount = [
                "--mount",
                f"type=bind,source={location},target=/wal",
                "-e",
                "POSTGRES_INITDB_WALDIR=/wal/segments",
            ]
        docker(
            "exec",
            "-e",
            "POSTGRES_PASSWORD",
            name,
            "sh",
            "-ec",
            'umask 077; printf %s "$POSTGRES_PASSWORD" >/tmp/lab-password',
            env=env,
        )
        docker(
            "run",
            "--rm",
            "-d",
            "--name",
            pg,
            "--network",
            "container:" + name,
            "--cpuset-cpus=" + cpus,
            "--memory=2g",
            "--shm-size=256m",
            "--pids-limit=160",
            "-e",
            "POSTGRES_PASSWORD",
            *mount,
            "postgres:17.12",
            "-c",
            "fsync=on",
            "-c",
            "synchronous_commit=on",
            "-c",
            "full_page_writes=on",
            "-c",
            "wal_sync_method=" + sync,
            "-c",
            "listen_addresses=127.0.0.1",
            "-c",
            "shared_preload_libraries=pg_stat_statements",
            "-c",
            "track_io_timing=on",
            "-c",
            "track_wal_io_timing=on",
            "-c",
            "log_min_duration_statement=100",
            "-c",
            "log_lock_waits=on",
            env=env,
        )
        stack.callback(docker, "rm", "-f", pg)
        docker(
            "exec",
            pg,
            "sh",
            "-ec",
            'test "$(cat /sys/fs/cgroup/cpuset.cpus.effective)" = "$1"',
            "sh",
            cpus,
        )
        execute(
            "sh",
            "-ec",
            "for n in $(seq 1 60); do pg_isready -h 127.0.0.1 -U postgres && exit 0; sleep 1; done; exit 1",
        )
        if mount:
            docker(
                "exec",
                pg,
                "sh",
                "-ec",
                'test "$(readlink "$PGDATA/pg_wal")" = /wal/segments',
            )
        yield pg


def slow_statements(log):
    """Keep timing and known verbs only. Never copy SQL text, arguments or identities."""
    pattern = re.compile(
        r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3}) UTC \[\d+\] LOG:\s+"
        r"duration: ([0-9]+(?:\.[0-9]+)?) ms\s+(?:statement|execute [^:\r\n]+):\s+"
        r"(BEGIN|SELECT|INSERT|UPDATE|DELETE|WITH|COMMIT|ROLLBACK|CREATE|DROP)\b"
    )
    for line in log.splitlines():
        match = pattern.match(line)
        if match and float(match[2]) >= 100:
            yield {"utc": match[1], "duration": float(match[2]), "op": match[3]}


def capture_slow(pg, destination):
    result = docker(
        "logs",
        pg,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
    )
    with destination.open("x", encoding="utf-8", newline="\n") as file:
        json.dump(
            list(slow_statements(result.stdout)),
            file,
            separators=(",", ":"),
            allow_nan=False,
        )
        file.write("\n")


def focus(name, execute, wal_root, out):
    """Repeat the affected experiments with fresh clusters and identical binaries."""
    execute(
        "sh",
        "-ec",
        "cd /build/release && sha256sum plain-raw plain-framework api-raw api-framework api-p05 perf-driver tx-framework > /results/binaries.txt",
    )
    with database(name, execute):
        execute(PYTHON, "-B", "tools/perf_focus.py", "storage-default")
    with database(name, execute, wal_root) as pg:
        try:
            for phase in ("storage-wal", "check", "placement", "trials", "steady"):
                execute(PYTHON, "-B", "tools/perf_focus.py", phase)
        finally:
            capture_slow(pg, out / "slow.json")


def launcher(out, quick, wal_root=None, *, hosted=None):
    out.mkdir(parents=True, exist_ok=False)
    name = "rustra-lab-" + secrets.token_hex(6)
    with tempfile.TemporaryDirectory() as work, ExitStack() as stack:
        source = Path(work)
        sources(source)
        (source / "tools").mkdir(exist_ok=True)
        for pattern in (
            "perf*.py",
            "perf-requirements.txt",
            "postgres.py",
            "reference_support.py",
        ):
            for f in (ROOT / "tools").glob(pattern):
                shutil.copyfile(f, source / "tools" / f.name)
        current = {
            p: (source / p).read_text(encoding="utf-8") for p in (SERVER, WORKLOAD)
        }
        # Archived experiments use G07 for their framework arm. P18.09
        # additionally builds the checked-out listener as the candidate.
        production = current[SERVER]
        current[SERVER] = clone_per_request(production)
        (source / SERVER).write_text(current[SERVER], encoding="utf-8", newline="\n")
        old, direct, old_workload = variants(current[SERVER], current[WORKLOAD])
        docker(
            "run",
            "-d",
            "--rm",
            "--init",
            "--name",
            name,
            "--cpuset-cpus=0-2" if hosted else "--cpuset-cpus=2-9",
            "--memory=9g",
            "--pids-limit=512",
            "-w",
            "/bench",
            IMAGE,
            "sleep",
            "infinity",
        )
        stack.callback(docker, "rm", "-f", name)
        docker("cp", str(source) + "/.", name + ":/bench/")
        docker("exec", name, "sh", "-ec", SETUP)
        docker("network", "disconnect", "bridge", name)
        stack.callback(docker, "cp", name + ":/results/.", str(out))

        def execute(*args):
            docker(
                "exec",
                "-e",
                "CARGO_NET_OFFLINE=true",
                "-e",
                "CARGO_TARGET_DIR=/build",
                "-e",
                "CARGO_BUILD_JOBS=3" if hosted else "CARGO_BUILD_JOBS=6",
                "-e",
                "RUSTRA_PERF_OUT=/results",
                name,
                *args,
            )

        def release(targets):
            execute(
                "sh",
                "-ec",
                f"cargo build --locked --release --manifest-path {MANIFEST} {targets}",
            )

        def replace(path, text):
            (source / path).write_text(text, encoding="utf-8", newline="\n")
            docker("cp", str(source / path), name + ":/bench/" + path.as_posix())
            execute("touch", path.as_posix())

        if not quick and wal_root is None:
            replace(SERVER, old)
            replace(WORKLOAD, old_workload)
            release(
                "-p perf-plain --no-default-features --features framework; cp /build/release/perf-plain /build/release/plain-before"
            )
            release(
                "-p soak --bin bodies; cp /build/release/bodies /build/release/bodies-before"
            )
            release(
                "-p perf-api --features framework --example transaction; cp /build/release/examples/transaction /build/release/tx-before"
            )
            replace(SERVER, direct)
            release(
                "-p perf-plain --no-default-features --features framework; cp /build/release/perf-plain /build/release/plain-direct"
            )
            for path, text in current.items():
                replace(path, text)
        execute(PYTHON, "-B", "tools/perf_build.py")
        release(
            "-p perf-api --features framework --example transaction; cp /build/release/examples/transaction /build/release/tx-framework"
        )
        if hosted:
            return hosted(name, execute, replace, production, out)
        release("-p soak")
        if not quick and wal_root is None:
            execute(
                "sh",
                "-ec",
                "cd /build/release && sha256sum plain-before plain-raw plain-framework plain-direct bodies bodies-before tx-before tx-framework api-raw api-p05 api-framework perf-driver soak > /results/binaries.txt",
            )
        if wal_root is not None:
            focus(name, execute, wal_root, out)
            return
        stack.enter_context(database(name, execute))
        phases = (
            ["check"]
            if quick
            else [
                "profile",
                "wire",
                "check",
                "sql",
                "stream",
                "large",
                "interleaved",
                "trials",
                "steady",
                "smoke",
                "long",
                "latency",
            ]
        )
        for phase in phases:
            execute(PYTHON, "-B", "tools/perf_lab.py", phase)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("out", type=Path, help="A new directory to retain evidence")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--wal-root",
        type=Path,
        help="Run the P18.08c comparison with an empty disposable subdirectory on a separate durable disk",
    )
    mode.add_argument(
        "--check",
        action="store_true",
        help="Rehearse the full protocol without the timed series",
    )
    args = parser.parse_args()
    launcher(args.out.resolve(), args.check, args.wal_root)
