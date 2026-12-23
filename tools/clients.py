"""Build the three generated clients and run them against one ephemeral service."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import urllib.request
from concurrent.futures import ThreadPoolExecutor

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools" / "clients"
BIN = ROOT / "target" / "debug"
EXT = ".exe" if os.name == "nt" else ""


def run(*args, **kwargs):
    subprocess.run(args, cwd=ROOT, timeout=600, check=True, **kwargs)


def main():
    run("cargo", "build", "--locked", "-p", "rustra-cli", "-p", "users")
    with tempfile.TemporaryDirectory(prefix="rustra clients ", dir=ROOT / "target") as tmp:
        with subprocess.Popen([BIN / ("users" + EXT), "--docs", "--ephemeral"],
                              cwd=ROOT, stdout=subprocess.PIPE, text=True) as host:
            try:
                with ThreadPoolExecutor(1) as pool:
                    try:
                        line = pool.submit(host.stdout.readline).result(timeout=15)
                    except TimeoutError:
                        host.kill()
                        raise
                if not line.startswith("Listening on 127.0.0.1:"):
                    raise RuntimeError("Unexpected server address")
                base = "http://" + line.strip().split()[-1]
                exercise(Path(tmp), base)
            finally:
                host.terminate()
                host.wait(timeout=10)


def exercise(root, base):
    def get(path):
        with urllib.request.urlopen(base + path, timeout=10) as response:
            return response.read()
    assert b"SwaggerUIBundle" in get("/docs")
    assert len(get("/docs/ui.js")) > 10000 and len(get("/docs/ui.css")) > 1000
    contract = root / "input.json"
    contract.write_bytes(get("/openapi.json"))
    cli = BIN / ("rustra" + EXT)
    first, second = root / "first", root / "second"
    for folder in (first, second):
        run(cli, "api", "export", "--input", contract, "--out", folder)
    snapshot = {f.name: f.read_bytes() for f in first.iterdir()}
    assert snapshot == {f.name: f.read_bytes() for f in second.iterdir()}, "Non-deterministic export"
    reference = ROOT / "examples" / "users" / "generated"
    assert snapshot == {f.name: f.read_bytes() for f in reference.iterdir()}, "Update the reviewed users contract"
    assert len(json.loads((first / "postman.json").read_bytes())["item"]) == 3
    run(cli, "api", "check", "--baseline", contract, "--current", first / "openapi.json")
    env = dict(os.environ, RUSTRA_BASE=base, RUSTRA_CLIENT_RS=str(first / "client.rs"))
    run("cargo", "run", "--quiet", "--locked", "--manifest-path", "fixtures/client/Cargo.toml",
        "--target-dir", "target/client-check", env=env)
    shutil.copyfile(TOOLS / "smoke.ts", first / "smoke.ts")
    run("node", TOOLS / "node_modules/typescript/bin/tsc", "--strict", "--target", "es2022",
        "--module", "commonjs", first / "smoke.ts")
    run("node", first / "smoke.js", base)
    run("javac", "-d", first, first / "Client.java", TOOLS / "Smoke.java")
    run("java", "-cp", first, "Smoke", base)
    print("Passed: local documentation, identical exports, Postman and Rust, TypeScript, Java clients")


if __name__ == "__main__":
    main()
