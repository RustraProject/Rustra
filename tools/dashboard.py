"""Parse the dashboard queries with Prometheus and import the dashboard into a disposable Grafana."""
import base64
import json
import os
import secrets
import subprocess
import time

from postgres import ROOT
from security import request

PROM = "prom/prometheus:v3.5.0"
GRAFANA = "grafana/grafana:12.3.2"


def check_metrics(text):
    subprocess.run(["docker", "run", "--rm", "-i", "--network", "none", "--entrypoint", "/bin/promtool",
                    PROM, "check", "metrics"], input=text.encode(), check=True, timeout=360)


def check_promql(dashboard):
    rules = []
    for panel in dashboard["panels"]:
        for target in panel["targets"]:
            expr = target["expr"].replace("$service", "frontend|backend").replace("$__rate_interval", "2m")
            rules.append({"record": "rustra:panel_" + str(panel["id"]), "expr": expr})
    assert len(rules) == 8
    raw = json.dumps({"groups": [{"name": "dashboard", "rules": rules}]}).encode()
    subprocess.run(["docker", "run", "--rm", "-i", "--network", "none", "--entrypoint", "/bin/promtool",
                    PROM, "check", "rules", "/dev/stdin"], input=raw, check=True, timeout=360)


def check_import(dashboard):
    password = secrets.token_urlsafe(32)
    env = dict(os.environ, GF_SECURITY_ADMIN_PASSWORD=password)
    container = subprocess.check_output([
        "docker", "run", "--rm", "-d", "-p", "127.0.0.1::3000", "-e", "GF_SECURITY_ADMIN_PASSWORD",
        "-e", "GF_ANALYTICS_REPORTING_ENABLED=false", "-e", "GF_ANALYTICS_CHECK_FOR_UPDATES=false",
        "-e", "GF_ANALYTICS_CHECK_FOR_PLUGIN_UPDATES=false", "-e", "GF_PLUGINS_PREINSTALL_DISABLED=true",
        GRAFANA
    ], text=True, env=env, timeout=360).strip()
    try:
        address = subprocess.check_output(["docker", "port", container, "3000/tcp"], text=True, timeout=15)
        base = "http://127.0.0.1:" + str(int(address.rsplit(":", 1)[1]))
        until = time.monotonic() + 120
        while True:
            try:
                request(base + "/api/health", 200)
                break
            except (OSError, AssertionError):
                if time.monotonic() >= until:
                    raise
                time.sleep(0.5)
        token = base64.b64encode(("admin:" + password).encode()).decode()
        headers = {"Authorization": "Basic " + token, "Content-Type": "application/json"}
        response, _ = request(base + "/api/dashboards/db", 200, "POST", headers,
                              json.dumps({"dashboard": dashboard}).encode())
        assert json.loads(response)["status"] == "success"
        raw, _ = request(base + "/api/dashboards/uid/" + dashboard["uid"], 200, headers=headers)
        saved = json.loads(raw)["dashboard"]
        assert [p["targets"] for p in saved["panels"]] == [p["targets"] for p in dashboard["panels"]]
        print("Grafana import and readback passed for all eight panels")
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=True, timeout=30, stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    data = json.loads((ROOT / "ops/grafana.json").read_text(encoding="utf-8"))
    check_promql(data)
    check_import(data)
