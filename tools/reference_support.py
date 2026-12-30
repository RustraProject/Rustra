"""Black-box checks shared by the Rustra examples and the adoption comparison."""

import json
import os
import queue
import re
import secrets
import subprocess
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import ProxyHandler, Request, build_opener

from postgres import run, temporary_postgres

MANIFEST = Path("fixtures/reference/Cargo.toml")
SUMMER = MANIFEST.parent / "summer/Cargo.toml"
EXE = ".exe" if os.name == "nt" else ""
HTTP = build_opener(ProxyHandler({}))


def sql(container, database, statement):
    return run(
        "docker",
        "exec",
        "-i",
        container,
        "psql",
        "-XAt",
        "-U",
        "postgres",
        "-d",
        database,
        "-v",
        "ON_ERROR_STOP=1",
        input=statement,
        text=True,
        stdout=subprocess.PIPE,
        timeout=30,
    ).stdout.strip()


@contextmanager
def process(binary, args, env):
    ready = queue.Queue()
    with subprocess.Popen(
        [binary, *args],
        env=dict(env, PORT="0"),
        cwd=binary.parent,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        encoding="utf-8",
        errors="replace",
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    ) as proc:

        def drain():
            for line in proc.stdout:
                if match := re.search(r"Listening on 127\.0\.0\.1:(\d+)", line):
                    ready.put("http://127.0.0.1:" + match[1])
            ready.put(None)

        reader = threading.Thread(target=drain, daemon=True)
        reader.start()
        try:
            url = ready.get(timeout=60)
            if not url:
                raise RuntimeError(f"{binary.name} exited before readiness ({proc.wait()})")
            yield url, proc
        finally:
            if proc.poll() is None:
                proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=10)
            reader.join(5)


def request(url, expected, body=None, token=None, headers=None):
    fields = dict(headers or {})
    if token:
        fields["Authorization"] = "Bearer " + token
    if body is not None:
        fields.setdefault("Content-Type", "application/json")
        if not isinstance(body, bytes):
            body = json.dumps(body).encode()
    try:
        response = HTTP.open(Request(url, data=body, headers=fields), timeout=12)
    except HTTPError as e:
        response = e
    with response:
        payload = response.read()
        if response.status != expected:
            raise AssertionError(
                f"{url} expected {expected}, got {response.status}: {payload[:170]!r}"
            )
        if "application/json" in response.headers.get("Content-Type", ""):
            payload = json.loads(payload)
        return payload, response.headers


def eventually(check, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            if check():
                return
        except (URLError, OSError, AssertionError):
            pass
        time.sleep(0.1)
    raise AssertionError("Expected condition was not reached")


def directory(binary, version=False):
    with temporary_postgres() as (container, base, env):
        reader, writer = secrets.token_hex(32), secrets.token_hex(32)
        env.update(DATABASE_URL=base + "/rustra", DIRECTORY_READER=reader, DIRECTORY_WRITER=writer)
        for _ in range(2):
            run(binary, "migrate", env=env, timeout=20)
        contract = json.loads(run(binary, "export", stdout=subprocess.PIPE, timeout=20).stdout)
        assert contract["paths"]["/users"]["post"]["security"] == [{"directory": []}]
        assert "email" not in contract["components"]["schemas"]["User"]["properties"]
        docs = json.dumps(contract, indent=2, sort_keys=True)
        statuses = []
        errors = {}

        def call(path, code, body=None, token=reader, headers=None):
            data, _ = request(url + path, code, body, token, headers)
            statuses.append(code)
            if code >= 400:
                errors[code] = data["error"]
            return data

        with process(binary, ["serve"], env) as (url, _):
            assert call("/openapi.json", 200, token=None) == contract
            assert call("/users", 200) == []
            call("/users", 401, token=None)
            call("/users", 401, token="wrong")
            ada = {"name": "Ada", "email": "ada@example.test"}
            call("/users", 403, ada)
            call("/users", 422, dict(ada, name="   "), writer)
            call("/users", 422, dict(ada, email="missing"), writer)
            call("/users", 400, b"{", writer)
            call("/users", 415, ada, writer, {"Content-Type": "text/plain"})
            call("/users", 413, dict(ada, name="x" * 5000), writer)
            assert call("/users", 201, ada, writer) == {"name": "Ada", "id": 1}
            assert call("/users", 200, token=writer) == [{"name": "Ada", "id": 1}]
            second = call("/users", 201, {"name": "Lin", "email": "lin@example.test"}, writer)
            assert second == {"name": "Lin", "id": 2}
            call("/users", 409, dict(ada, email="ADA@example.test"), writer)
            assert call("/users?page=2&size=1", 200) == [second]
            call("/users?page=0", 422)
            call("/users?size=101", 422)
            call("/users?size=abc", 400)
            call("/users/99", 404)
            assert call("/users/2", 200) == second
            if version:
                assert call("/version", 200, token=None) == b"v1"
        with process(binary, ["serve"], env) as (url, _):
            assert call("/users/2", 200) == second
        assert sql(container, "rustra", "SELECT count(*) FROM directory_users") == "2"
        print(
            f"{binary.name}: {len(statuses)} HTTP assertions, two migrations, restart passed",
            flush=True,
        )
        return {
            "statuses": statuses,
            "errors": errors,
            "openapi_lines": len(docs.splitlines()),
        }, contract
