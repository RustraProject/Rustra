"""Exercise disposable storage engines on loopback. A missing dependency fails its job."""
import argparse
from contextlib import contextmanager
from http.client import HTTPException
import json
import os
from pathlib import Path
import queue
import secrets
import subprocess
import threading
import time
import urllib.request

from postgres import ROOT, loopback_url, temporary_postgres

TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
BIN = TARGET / "debug" / ("storage-contract.exe" if os.name == "nt" else "storage-contract")
IMAGES = {"mysql": ("mysql:8.4.7", 3306), "mongodb": ("mongo:8.0.17", 27017),
          "redis": ("redis:8.4.0", 6379), "search": ("opensearchproject/opensearch:2.19.4", 9200)}


def docker(*args):
    return subprocess.check_output(["docker", *args], timeout=45, text=True).strip()


def ready(engine, ident, url):
    if engine == "search":
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(url + "/_cluster/health", timeout=4) as response:
            return json.load(response)["status"] in ("yellow", "green")
    command = {
        "redis": ["redis-cli", "ping"],
        "mysql": ["sh", "-c", 'MYSQL_PWD="$MYSQL_PASSWORD" mysql -h127.0.0.1 -ucatalog catalog -e "SELECT 1"'],
        "mongodb": ["sh", "-c", 'test "$(cat /proc/1/comm)" = mongod && exec mongosh "$@"',
                    "ready", "--quiet", "--eval",
                    "db.auth(process.env.MONGO_INITDB_ROOT_USERNAME, process.env.MONGO_INITDB_ROOT_PASSWORD); "
                    "db.runCommand({connectionStatus:1}).authInfo.authenticatedUsers.length",
                    "admin"]
    }[engine]
    result = subprocess.run(["docker", "exec", ident, *command], capture_output=True, timeout=10)
    return result.returncode == 0 and result.stdout.strip().endswith(b"PONG" if engine == "redis" else b"1")


@contextmanager
def temporary_engine(engine):
    password = secrets.token_hex(24)
    image, port = IMAGES[engine]
    envs = {
        "mysql": dict(MYSQL_ROOT_PASSWORD=secrets.token_hex(24), MYSQL_USER="catalog",
                      MYSQL_PASSWORD=password, MYSQL_DATABASE="catalog"),
        "mongodb": dict(MONGO_INITDB_ROOT_USERNAME="catalog", MONGO_INITDB_ROOT_PASSWORD=password),
        "redis": dict(REDISCLI_AUTH=password),
        "search": {"discovery.type": "single-node", "DISABLE_INSTALL_DEMO_CONFIG": "true",
                   "DISABLE_SECURITY_PLUGIN": "true", "OPENSEARCH_JAVA_OPTS": "-Xms512m -Xmx512m"}
    }[engine]
    args = ["docker", "run", "--rm", "-d", "-p", f"127.0.0.1::{port}"]
    for key in envs:
        args += ["-e", key]
    args.append(image)
    if engine == "redis":
        args += ["sh", "-c", 'exec redis-server --save "" --appendonly no --requirepass "$REDISCLI_AUTH"']
    ident = subprocess.check_output(args, env=dict(os.environ, **envs), text=True, timeout=900).strip()
    try:
        local = int(docker("port", ident, f"{port}/tcp").rsplit(":", 1)[1])
        if engine == "search":
            url = f"http://127.0.0.1:{local}"
        elif engine == "mongodb":
            url = loopback_url(engine, local, "catalog", password, "/", "authSource=admin&directConnection=true")
        elif engine == "mysql":
            url = loopback_url(engine, local, "catalog", password, "/catalog")
        else:
            url = loopback_url(engine, local, "", password, "/0")
        deadline = time.monotonic() + 180
        while True:
            try:
                if ready(engine, ident, url):
                    break
            except (OSError, ValueError, HTTPException, subprocess.TimeoutExpired):
                pass
            if time.monotonic() > deadline:
                raise TimeoutError(engine + " failed readiness")
            time.sleep(0.5)
        yield ident, url
    finally:
        subprocess.run(["docker", "rm", "-f", ident], check=True, stdout=subprocess.DEVNULL, timeout=45)


def redis_contract(ident, env):
    with temporary_postgres() as (_, base, _):
        proc = subprocess.Popen([BIN, "redis"], env=dict(env, RUSTRA_TEST_DATABASE_URL=base + "/rustra"),
                                text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        lines = queue.Queue()

        def watch():
            for line in proc.stdout:
                lines.put(line.strip())
            lines.put(None)

        threading.Thread(target=watch, daemon=True).start()
        paused = False
        try:
            while True:
                item = lines.get(timeout=60)
                if item is None:
                    break
                if item in ("pause", "resume"):
                    docker("pause" if item == "pause" else "unpause", ident)
                    paused = item == "pause"
                    proc.stdin.write("ok\n")
                    proc.stdin.flush()
                else:
                    print(item, flush=True)
            assert proc.wait(timeout=10) == 0
        finally:
            if paused:
                docker("unpause", ident)
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=10)
            proc.stdin.close()
            proc.stdout.close()


def isolation():
    """Inspect normal dependency trees in a separate consumer workspace."""
    drivers = {"cache": "rustra-cache", "redis": "redis", "sqlite": "sqlx-sqlite",
               "mysql": "sqlx-mysql", "mongodb": "mongodb", "search": "reqwest"}
    watched = set(drivers.values()) | {"sqlx-postgres", "rustra-web", "sea-orm", "diesel"}
    for feature, driver in drivers.items():
        args = ["--locked", "--manifest-path", "fixtures/storage/Cargo.toml", "--features", feature]
        tree = subprocess.check_output(["cargo", "tree", *args, "-e", "normal", "--prefix", "none"],
                                       cwd=ROOT, timeout=180, text=True)
        actual = watched & {line.split()[0] for line in tree.splitlines() if line}
        expected = {driver, "rustra-cache"} if feature == "redis" else {driver}
        if actual != expected:
            raise RuntimeError(f"{feature} expected {expected}, found {actual}")
        print(f"Isolated {feature}: {sorted(actual)}", flush=True)
    subprocess.run(["cargo", "check", "--locked", "--manifest-path", "fixtures/storage/Cargo.toml",
                    "--all-features", "--target-dir", TARGET], cwd=ROOT, check=True, timeout=1200)


def main():
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--engine", choices=["sqlite", *IMAGES])
    group.add_argument("--isolation", action="store_true", help="Check the separate storage consumer")
    args = parser.parse_args()
    if args.isolation:
        return isolation()
    engine = args.engine
    subprocess.run(["cargo", "build", "--locked", "-p", "storage-contract"], cwd=ROOT, timeout=1500, check=True)
    for name in ([engine] if engine else ["sqlite", "redis", "mysql", "mongodb", "search"]):
        print("Checking", name, flush=True)
        if name == "sqlite":
            subprocess.run([BIN, name], check=True, timeout=60)
            continue
        with temporary_engine(name) as (ident, url):
            env = dict(os.environ, RUSTRA_TEST_ENGINE_URL=url)
            if name == "redis":
                redis_contract(ident, env)
            else:
                subprocess.run([BIN, name], env=env, check=True, timeout=90)


if __name__ == "__main__":
    main()
