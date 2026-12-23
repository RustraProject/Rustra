"""Build the external consumer and run real loopback clients with isolated P10 credentials."""
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys

from security import access, configure, realm

ROOT = Path(__file__).resolve().parents[1]
CARGO = ["cargo", "test", "--locked", "--manifest-path", "fixtures/realtime/Cargo.toml",
         "--no-run", "--message-format=json-render-diagnostics"]


def main():
    suites = sys.argv[1:] or ["sse", "protocols"]
    if any(name not in ("sse", "protocols") for name in suites):
        raise SystemExit("usage: python -B tools/realtime.py [sse|protocols]")
    features = ["--features", "sse"] if suites == ["sse"] else ["--all-features"]
    env = dict(os.environ)
    env.setdefault("CARGO_TARGET_DIR", str(ROOT / "target/consumers"))
    records = subprocess.check_output(CARGO + features, cwd=ROOT, timeout=1500, env=env, text=True)
    executables = {}
    for line in records.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact" and "test" in item["target"]["kind"] and item["executable"]:
            executables[item["target"]["name"]] = item["executable"]
    if not set(suites).issubset(executables):
        raise RuntimeError("Missing real client test binary")
    with realm() as (issuer, admin):
        secret = secrets.token_urlsafe(32)
        configure(admin, "http://127.0.0.1:8080", secret, secrets.token_urlsafe(32))
        env["P14_ISSUER"] = issuer
        for name in ["alice", "bob", "reader", "no-scope", "wrong-audience", "generated"]:
            env["P14_" + name] = access(issuer, name, secret)
        for suite in suites:
            print("Running real client suite", suite, flush=True)
            result = subprocess.run([executables[suite], "--test-threads=1"],
                                    cwd=ROOT, env=env, timeout=150, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            print(result.stdout, flush=True)
            result.check_returncode()
            if "test result: ok. 0 passed" in result.stdout or "0 ignored" not in result.stdout:
                raise RuntimeError("Missing or skipped real client tests")


if __name__ == "__main__":
    main()
