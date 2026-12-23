"""Verify isolated Rustra services against PostgreSQL, Keycloak and an actual OTLP receiver."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import queue
import re
import secrets
import subprocess
import tempfile
import threading
import time
import socket
import urllib.parse

from dashboard import check_metrics
from postgres import ROOT, temporary_postgres
from security import realm, request, access, bearer

IMAGE = "otel/opentelemetry-collector-contrib:0.147.0"
CONFIG = ROOT / "ops/collector.yaml"
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
BIN = TARGET / "debug" / ("operations.exe" if os.name == "nt" else "operations")
TRACE = "1" + secrets.token_hex(16)[1:]


def docker(*args):
    return subprocess.check_output(["docker", *args], timeout=45, text=True).strip()


@contextmanager
def collector():
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as path:
        with receiver(Path(path)) as pair:
            yield pair


@contextmanager
def receiver(folder):
    user = ["--user", f"{os.getuid()}:{os.getgid()}"] if hasattr(os, "getuid") and os.getuid() else []
    if hasattr(os, "getuid") and not os.getuid():
        os.chown(folder, 10001, 10001)
        user = ["--user", "10001:10001"]
    container = subprocess.check_output([
        "docker", "run", "--rm", "-d", "-p", "127.0.0.1::4318", *user,
        "--mount", f"type=bind,source={folder},target=/tmp",
        "--mount", f"type=bind,source={CONFIG},target=/etc/rustra.yaml,readonly",
        IMAGE, "--config=/etc/rustra.yaml"
    ], text=True, timeout=360).strip()
    try:
        port = int(docker("port", container, "4318/tcp").rsplit(":", 1)[1])
        endpoint = f"http://127.0.0.1:{port}/v1/traces"
        until = time.monotonic() + 30
        while True:
            try:
                request(endpoint, 200, "POST", {"Content-Type": "application/json"}, b"{}")
                break
            except (OSError, AssertionError):
                if time.monotonic() >= until:
                    raise
                time.sleep(0.25)
        yield folder / 'rustra-traces.json', endpoint
    finally:
        subprocess.run(["docker", "rm", "-f", container], timeout=30, stdout=subprocess.DEVNULL, check=True)


def credentials(issuer, admin):
    api = admin("/rustra/clients", "POST", {"clientId": "rustra-api", "bearerOnly": True}, 201)
    roles = []
    for name in ("operator", "shutdown"):
        path = f"/rustra/clients/{api}/roles"
        admin(path, "POST", {"name": name}, 201)
        roles.append(admin(f"{path}/{name}"))
    scope = admin("/rustra/client-scopes", "POST", {"name": "rustra.manage", "protocol": "openid-connect",
        "attributes": {"include.in.token.scope": "true"}}, 201)

    def issue(name, grants, scoped=True):
        secret = secrets.token_urlsafe(32)
        client = admin("/rustra/clients", "POST", {
            "clientId": name, "secret": secret, "publicClient": False,
            "serviceAccountsEnabled": True, "standardFlowEnabled": False, "fullScopeAllowed": True,
            "protocolMappers": [{"name": "audience", "protocol": "openid-connect",
                "protocolMapper": "oidc-audience-mapper",
                "config": {"included.custom.audience": "rustra-api", "access.token.claim": "true"}}]
        }, 201)
        if scoped:
            admin(f"/rustra/clients/{client}/default-client-scopes/{scope}", "PUT", None, 204)
        if grants:
            user = admin(f"/rustra/clients/{client}/service-account-user")["id"]
            admin(f"/rustra/users/{user}/role-mappings/clients/{api}", "POST", grants, 204)
        return bearer(access(issuer, name, secret))
    return (issue("out", []), issue("unscoped", roles, False), issue("monitor", roles[:1]), issue("stop", roles))


@contextmanager
def service(name, issuer, endpoint, marker, **extras):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("RUSTRA_TEST_", "OTEL_"))}
    env.update(RUSTRA_TEST_SERVICE=name, RUSTRA_TEST_ISSUER=issuer, RUSTRA_TEST_OTLP=endpoint,
               RUSTRA_TEST_MARKER=marker, **extras)
    with tempfile.TemporaryFile() as logs:
        proc = subprocess.Popen([BIN], env=env, cwd=ROOT, stdout=subprocess.PIPE, stderr=logs)
        try:
            lines = queue.Queue()
            threading.Thread(target=lambda: lines.put(proc.stdout.readline()), daemon=True).start()
            line = lines.get(timeout=40).decode().strip()
            if not line.startswith("Listening on 127.0.0.1:"):
                raise RuntimeError(f"Local {name} service failed during setup")
            yield "http://" + line.split()[-1], proc, logs
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=10)
            proc.stdout.close()


def shutdown(svc, credential, marker, expected, flushed=True):
    url, proc, logs = svc
    headers = dict(credential, **{"Idempotency-Key": secrets.token_hex(12)})
    start = time.monotonic()
    request(url + "/manage/shutdown", 202, "POST", headers)
    assert proc.wait(timeout=7) == 0
    elapsed = time.monotonic() - start
    logs.seek(0)
    raw = logs.read().decode()
    for sensitive in [marker, credential["Authorization"].split()[-1], "postgres://", "SELECT $1", "10001?"]:
        assert sensitive not in raw
    events = [json.loads(line)["fields"] for line in raw.splitlines()]
    assert events[0]["event"] == "starting"
    assert events[-1]["event"] == "shutdown" and events[-1]["flushed"] == flushed
    http = [e for e in events if e.get("event") == "http"]
    assert all(len(e["request_id"]) == 16 and len(e["trace_id"]) == 32 for e in http)
    assert len({e["request_id"] for e in http}) == len(http)
    if expected:
        assert any(e["trace_id"] == TRACE and e["route"] == expected for e in http)
    else:
        assert sum(e["route"] == "/ping" for e in http) == 80
        assert len(events) == len(http) + 2, "Unexpected log amplification"
        assert events[-1]["dropped"] > 0
    print(f"Shutdown in {elapsed:.3f}s, JSON logs verified, flushed={flushed}", flush=True)


def probe(base, ready=200):
    request(base + "/health/live", 200)
    request(base + "/health/startup", 200)
    request(base + "/health/ready", ready)


def metrics(url, operator):
    raw, headers = request(url + "/manage/metrics", 200, headers=operator)
    assert headers["Content-Type"].startswith("text/plain; version=0.0.4")
    return raw.decode()


def verify_traces(trace_file, marker, stopping=False):
    until = time.monotonic() + 12
    while True:
        try:
            raw = trace_file.read_text(encoding="utf-8")
            assert not any(v in raw for v in [marker, "SELECT $1", "postgres://", "/people/10001"])
            seen = {}
            closed = set()
            for line in raw.splitlines():
                for resource in json.loads(line)["resourceSpans"]:
                    service_name = next(a["value"]["stringValue"] for a in resource["resource"]["attributes"]
                                        if a["key"] == "service.name")
                    for scope in resource["scopeSpans"]:
                        for span in scope["spans"]:
                            if span["name"] == "POST /manage/shutdown":
                                closed.add(service_name)
                            if span["traceId"] == TRACE:
                                seen[service_name, span["name"]] = span
            chain = [seen["frontend", "GET /orders/{order}"], seen["frontend", "HTTP GET"],
                     seen["backend", "GET /people/{user}"], seen["backend", "postgresql SELECT"]]
            if not stopping or closed == {"frontend", "backend"}:
                break
        except (KeyError, json.JSONDecodeError, FileNotFoundError):
            pass
        if time.monotonic() >= until:
            raise AssertionError("Expected HTTP, SQL or shutdown spans missing from Collector")
        time.sleep(0.25)
    assert chain[0]["parentSpanId"] == "0123456789abcdef"
    assert all(child["parentSpanId"] == parent["spanId"] for parent, child in zip(chain, chain[1:]))
    print("Collector verified HTTP -> HTTP client -> HTTP -> SQL parent IDs" +
          (" and final shutdown spans" if stopping else ""), flush=True)


def exercise(issuer, credentials, trace_file, endpoint, container, url):
    out, unscoped, operator, stop = credentials
    marker = secrets.token_hex(18)
    with service("backend", issuer, endpoint, marker, RUSTRA_TEST_DATABASE_URL=url) as backend, \
         service("frontend", issuer, endpoint, marker, RUSTRA_TEST_BACKEND=backend[0]) as frontend:
        api, web = backend[0], frontend[0]
        probe(web)
        probe(api)
        print("Startup, live and ready passed with and without PostgreSQL", flush=True)
        for route in ["/manage/status", "/manage/settings", "/manage/metrics"]:
            request(api + route, 401)
            request(api + route, 403, headers=out)
            request(api + route, 403, headers=unscoped)
        request(api + "/manage/shutdown", 401, "POST")
        request(api + "/manage/shutdown", 403, "POST", operator)
        request(api + "/manage/shutdown", 400, "POST", stop)
        settings = json.loads(request(api + "/manage/settings", 200, headers=operator)[0])
        assert settings == {"service": "backend", "server": {"port": urllib.parse.urlsplit(api).port, "shutdown_ms": 3000}}
        state = json.loads(request(api + "/manage/status", 200, headers=operator)[0])
        assert state == {"phase": "ready", "ready": True}
        print("Management scope, roles, secret allowlist and shutdown guard passed", flush=True)
        headers = {"traceparent": f"00-{TRACE}-0123456789abcdef-01", "Authorization": "Bearer " + marker}
        _, reply = request(web + "/orders/" + marker + "?q=" + marker, 200, headers=headers)
        assert reply["x-trace-id"] == TRACE
        verify_traces(trace_file, marker)
        for base in (web, api):
            text = metrics(base, operator)
            assert all(value not in text for value in (marker, "/people/10001", TRACE, "?q=", "http://"))
            assert "rustra_http_requests_total" in text and "rustra_http_request_duration_seconds_bucket" in text
        assert 'route="/people/{user}"' in text and "rustra_sql_duration_seconds_count" in text
        check_metrics(text)
        print("Prometheus parsed the protected scrape", flush=True)
        docker("pause", container)
        try:
            probe(api, 503)
            probe(web)
            assert not json.loads(request(api + "/manage/status", 200, headers=operator)[0])["ready"]
            request(api + "/people/10001", 503)
            request(api + "/health/live", 200)
        finally:
            docker("unpause", container)
        start = time.monotonic()
        while True:
            try:
                request(api + "/health/ready", 200)
                break
            except AssertionError:
                if time.monotonic() - start > 10:
                    raise
                time.sleep(0.1)
        elapsed = time.monotonic() - start
        assert elapsed < 10
        request(api + "/people/10001", 200)
        print(f"PostgreSQL outage ready=503 live=200, recovery in {elapsed:.3f}s (limit 10s)", flush=True)
        shutdown(frontend, stop, marker, "/orders/{order}")
        shutdown(backend, stop, marker, "/people/{user}")
        verify_traces(trace_file, marker, True)

    with socket.socket() as blocked:
        blocked.bind(("127.0.0.1", 0))
        missing = f"http://127.0.0.1:{blocked.getsockname()[1]}/v1/traces"
        with service("offline", issuer, missing, marker) as offline:
            start = time.monotonic()
            for _ in range(80):
                request(offline[0] + "/ping", 200)
            elapsed = time.monotonic() - start
            assert elapsed < 10

            def count(name):
                return int(re.search("^rustra_otlp_" + name + r'\{[^}]*\} (\d+)', text, re.M)[1])

            until = time.monotonic() + 4
            while True:
                text = metrics(offline[0], operator)
                if count("export_errors_total") > 0:
                    break
                assert time.monotonic() < until, "No failed batch reported"
                time.sleep(0.1)
            assert count("spans_dropped_total") > 0
            assert count("pending_spans") <= 16 + 64
            print(f"Missing collector, 80/80 HTTP requests in {elapsed:.3f}s, bounded queue", flush=True)
            shutdown(offline, stop, marker, None, False)


def main():
    subprocess.run(["cargo", "build", "--locked", "-p", "operations"], cwd=ROOT, timeout=1200, check=True)
    with collector() as (trace_file, endpoint), realm() as (issuer, admin), temporary_postgres() as (db, base, _):
        exercise(issuer, credentials(issuer, admin), trace_file, endpoint, db, base + "/rustra")


if __name__ == "__main__":
    main()
