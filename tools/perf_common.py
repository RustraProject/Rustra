"""Shared release measurements. Only connect to children on loopback."""

import json
import math
import os
import platform
import queue
import subprocess
import threading
import time
from pathlib import Path

import psutil

ROOT = Path(__file__).resolve().parents[1]
OUT = Path(os.environ.get("RUSTRA_PERF_OUT", ROOT / "target/p18")).resolve()
BIN = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "release"
EXE = ".exe" if os.name == "nt" else ""
clock = time.perf_counter


def describe():
    return {
        "os": platform.platform(),
        "cpu": platform.processor(),
        "logical": psutil.cpu_count(),
        "physical": psutil.cpu_count(logical=False),
        "ram": psutil.virtual_memory().total,
        "python": platform.python_version(),
        "psutil": psutil.__version__,
        "rustc": subprocess.check_output(["rustc", "-Vv"], text=True).strip(),
        "cargo": subprocess.check_output(["cargo", "-V"], text=True).strip(),
        "build_profile": "release",
        "workers": 2,
        "logging": False,
    }


def emit(file, **data):
    file.write(json.dumps(data, separators=(",", ":"), allow_nan=False) + "\n")
    file.flush()


def latency(samples):
    if not samples:
        raise ValueError("No latency samples")
    ordered = sorted(samples)
    return {
        f"p{p}_us": ordered[math.ceil(p * len(ordered) / 100) - 1] for p in (50, 95, 99)
    }


def pin_workers(pid, cores):
    # The release binaries start two Tokio workers before accepting requests.
    # Leave the main thread and the stdin reader on the server CPU set.
    deadline = clock() + 2
    task = Path("/proc") / str(pid) / "task"
    while True:
        workers = []
        for thread in task.iterdir():
            try:
                if (thread / "comm").read_text().strip() in {
                    "tokio-rt-worker",
                    "tokio-runtime-w",
                }:
                    workers.append(int(thread.name))
            except FileNotFoundError:
                continue
        if len(workers) >= len(cores):
            break
        if clock() >= deadline:
            raise RuntimeError("Could not identify Tokio worker threads")
        time.sleep(0.005)
    for tid, cpu in zip(sorted(workers), cores):
        os.sched_setaffinity(tid, {cpu})
        if os.sched_getaffinity(tid) != {cpu}:
            raise RuntimeError("Unexpected Tokio worker placement")


class Child:
    def __init__(self, path, **variables):
        self.lines = queue.Queue()
        self.start = clock()
        command = path if isinstance(path, list) else [path]
        pinned = os.environ.get("RUSTRA_PERF_SERVER_CPUS")
        if pinned:
            cpus = {int(cpu) for cpu in pinned.split(",")}
            command = ["taskset", "--cpu-list", pinned, *command]
        self.proc = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            env=dict(os.environ, TOKIO_WORKER_THREADS="2") | variables,
            text=True,
            encoding="utf-8",
        )
        self.reader = threading.Thread(target=self.drain, daemon=True)
        self.reader.start()
        try:
            address = self.line(30).removeprefix("Listening on ")
            if not address.startswith("127.0.0.1:"):
                raise RuntimeError("Expected a loopback address")
            self.port = int(address.split(":")[1])
            self.stats = psutil.Process(self.proc.pid)
            if pinned and any(
                os.sched_getaffinity(t.id) != cpus for t in self.stats.threads()
            ):
                raise RuntimeError("Unexpected server thread affinity")
            if pinned and (workers := os.environ.get("RUSTRA_PERF_WORKER_CPUS")):
                cores = tuple(map(int, workers.split(",")))
                if len(set(cores)) != 2 or len(cores) != 2 or not set(cores) <= cpus:
                    raise ValueError("Expected two distinct server CPUs")
                pin_workers(self.proc.pid, cores)
        except BaseException:
            self.abort()
            raise

    def drain(self):
        for line in self.proc.stdout:
            self.lines.put(line.strip())
        self.lines.put(None)

    def line(self, timeout=5):
        row = self.lines.get(timeout=timeout)
        if row is None:
            raise RuntimeError(f"Unexpected exit {self.proc.poll()}")
        return row

    def send(self, line):
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()

    def cpu(self):
        values = self.stats.cpu_times()
        return values.user + values.system

    def rss(self):
        return self.stats.memory_info().rss

    def stop(self, timeout=5):
        start = clock()
        self.send("stop")
        code = self.proc.wait(timeout=timeout)
        if code:
            raise RuntimeError(f"Server exited with {code}")
        return round((clock() - start) * 1e6)

    def abort(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=10)
        self.reader.join(1)
        self.proc.stdin.close()
        self.proc.stdout.close()
