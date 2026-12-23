"""Build, test and serve generated projects against a disposable PostgreSQL instance."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import queue
import secrets
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

from postgres import ROOT, loopback_url, temporary_postgres

EXE = ".exe" if os.name == "nt" else ""
TARGET = ROOT / "target"
CLI = TARGET / "debug" / ("rustra" + EXE)
APPS = TARGET / "cli-apps"


def rustra(root, env, *args, expected=0):
    proc = subprocess.run([CLI, *args, "--json"], cwd=root, env=env, stdout=subprocess.PIPE, timeout=60)
    data = json.loads(proc.stdout)
    assert proc.returncode == expected, (args, data)
    return data


@contextmanager
def serve(binary, project, env):
    proc = subprocess.Popen([binary, "--ephemeral"], cwd=project, env=env, stdout=subprocess.PIPE)
    try:
        lines = queue.Queue()
        threading.Thread(target=lambda: lines.put(proc.stdout.readline()), daemon=True).start()
        line = lines.get(timeout=20).decode().strip()
        assert line.startswith("Listening on 127.0.0.1:"), line
        yield "http://" + line.split()[-1]
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=10)
        proc.stdout.close()


def request(url, status=200, body=None):
    data = None if body is None else json.dumps(body).encode()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"})
    try:
        response = opener.open(req, timeout=10)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        payload = response.read()
        assert response.status == status, (url, response.status, payload)
        if status < 400:
            return json.loads(payload)


def sql(container, query):
    proc = subprocess.run(
        ["docker", "exec", "-i", container, "psql", "-XAtq", "-U", "postgres", "-d", "rustra",
         "-v", "ON_ERROR_STOP=1"], input=query.encode(), stdout=subprocess.PIPE, check=True, timeout=20
    )
    return proc.stdout


def schema(project, env, container):
    secret = secrets.token_hex(16)
    sql(container, f"""
        CREATE TABLE people(id integer PRIMARY KEY, label text NOT NULL, active boolean, password_hash text);
        INSERT INTO people VALUES(4, 'Ada', NULL, 'never expose');
        CREATE TABLE unsupported(id integer PRIMARY KEY, payload jsonb);
        CREATE ROLE catalog_reader LOGIN PASSWORD '{secret}';
        GRANT SELECT ON people, unsupported TO catalog_reader;
        ALTER ROLE catalog_reader SET default_transaction_read_only = on;
    """)
    local = urllib.parse.urlsplit(env["DATABASE_URL"])
    env["RUSTRA_TEST_DATABASE_URL"] = loopback_url("postgres", local.port, "catalog_reader", secret, local.path)
    snapshot = """
        SELECT table_name,column_name,data_type,is_nullable FROM information_schema.columns
        WHERE table_schema='public' ORDER BY table_name,ordinal_position;
        SELECT * FROM people;
        SELECT * FROM unsupported;
    """
    before = sql(container, snapshot)
    for kind in ("entity", "resource"):
        args = ["generate", kind, "person", "--from-table", "people"]
        preview = rustra(project, env, *args, "--dry-run")
        assert "Option<bool>" in json.dumps(preview)
        assert not (project / "src/modules/person" / (kind + ".rs")).exists()
        rustra(project, env, *args)
        assert before == sql(container, snapshot)
    for table in ("unsupported", "absent", "bad.table"):
        data = rustra(project, env, "generate", "resource", "other", "--from-table", table, expected=2)
        assert secret not in json.dumps(data)
        assert not (project / "src/modules/other").exists()
    assert before == sql(container, snapshot)
    env.pop("RUSTRA_TEST_DATABASE_URL")
    print("Schema preview, read-only generation, unsupported types and snapshots passed", flush=True)


def exercise(parent, name, template, env, container=None):
    print("Checking", template, flush=True)
    flags = []
    if container:
        flags = ["--database", "postgres", "--openapi", "--docker"]
    if template == "modular":
        flags = ["--openapi"]
    args = ["new", name, "--template", template, *flags]
    project = parent / name
    rustra(parent, env, *args, "--dry-run")
    assert not project.exists()
    rustra(parent, env, *args)
    if container:
        schema(project, env, container)
        assert (project / "Dockerfile").exists()
    commands = [
        ("module", "user"), ("controller", "user"), ("service", "user"),
        ("repository", "user"), ("entity", "user"), ("migration", "create_users"),
        ("resource", "product"), ("test", "payment")
    ]
    for kind, item in commands:
        rustra(project, env, "generate", kind, item)
        replay = rustra(project, env, "generate", kind, item)
        assert all(f["action"] == "unchanged" for f in replay["files"])
    for command in (["doctor"], ["inspect"], ["dependencies"], ["routes"], ["architecture", "check"]):
        report = rustra(project, env, *command)
        assert not report["errors"], report
    rustra(project, env, "api", "export")
    contract = json.loads((project / "api/openapi.json").read_bytes())
    for task in ("test", "build"):
        subprocess.run(["cargo", task, "--quiet"], cwd=project, env=env, check=True, timeout=1200)
    binary = APPS / "debug" / (name + EXE)
    if container:
        subprocess.run([binary, "--migrate"], cwd=project, env=env, check=True, timeout=30)
    with serve(binary, project, env) as url:
        assert request(url + "/hello")["message"] == "Hello from Rustra"
        assert request(url + "/user")["message"] == "user"
        request(url + "/missing", 404)
        request(url + "/products", 422, {"name": "  "})
        item = request(url + "/products", 201, {"name": " Desk "})
        assert item == {"id": 1, "name": "Desk"}
        assert request(url + "/products") == [item]
        if template == "minimal":
            request(url + "/openapi.json", 404)
        else:
            assert request(url + "/openapi.json") == contract
        if template == "modular":
            request(url + "/welcome")
        if container:
            request(url + "/health/live")
            request(url + "/health/ready")
            assert request(url + "/persons") == [{"id": 4, "label": "Ada", "active": None}]
            request(url + "/persons", 405, {"label": "changed"})
            assert sql(container, "SELECT name FROM products;") == b"Desk\n"
    print(template, "generated tests, build, HTTP and replay passed", flush=True)


def image_test(parent, env):
    """Build the generated recipe against a local workspace and probe the running container."""
    project = parent / "packed"
    rustra(parent, env, "new", project.name, "--docker", "--openapi")
    rustra(project, env, "generate", "resource", "product")
    image_file = parent / "image-id"
    subprocess.run(
        ["docker", "buildx", "build", "--load", "--iidfile", image_file, "--build-context",
         "framework=.", project], cwd=ROOT, timeout=1200, check=True
    )
    image = image_file.read_text().strip()
    container = subprocess.check_output(
        ["docker", "run", "--rm", "-d", "-p", "127.0.0.1::8080", image], text=True, timeout=60
    ).strip()
    try:
        address = subprocess.check_output(["docker", "port", container, "8080/tcp"], text=True, timeout=15)
        url = "http://127.0.0.1:" + str(int(address.strip().rsplit(":", 1)[1]))
        until = time.monotonic() + 30
        while True:
            try:
                assert request(url + "/hello")["message"] == "Hello from Rustra"
                break
            except OSError:
                if time.monotonic() >= until:
                    raise
                time.sleep(0.25)
        assert "/products" in request(url + "/openapi.json")["paths"]
        request(url + "/products", 201, {"name": "Chair"})
        assert request(url + "/products") == [{"id": 1, "name": "Chair"}]
        print("Generated container build and HTTP passed", flush=True)
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=True, timeout=30, stdout=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", action="store_true", help="Also build and serve a generated Docker image")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "-p", "rustra-cli", "--target-dir", TARGET],
                   cwd=ROOT, check=True, timeout=1200)
    env = dict(os.environ, CARGO_TARGET_DIR=str(APPS), CARGO_PROFILE_DEV_DEBUG="0")
    for key in ("DATABASE_URL", "RUSTRA_TEST_DATABASE_URL", "RUSTRA__SERVER__PORT"):
        env.pop(key, None)
    with tempfile.TemporaryDirectory(prefix="Rustra آزمون ", dir=TARGET) as tmp:
        parent = Path(tmp)
        if args.image:
            image_test(parent, env)
        exercise(parent, "tiny-service", "minimal", env)
        exercise(parent, "modules-demo", "modular", env)
        with temporary_postgres() as (container, base, _):
            exercise(parent, "business", "enterprise", dict(env, DATABASE_URL=base + "/rustra"), container)


if __name__ == "__main__":
    main()
