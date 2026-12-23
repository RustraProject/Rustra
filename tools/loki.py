"""Check the exact Alloy snippet in the operations guide against an isolated Loki."""
from contextlib import contextmanager
import http.client
import json
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from urllib.parse import urlencode

from postgres import ROOT
from security import request


@contextmanager
def container(*options):
    ident = subprocess.check_output(["docker", "run", "--rm", "-d", *options], text=True, timeout=360).strip()
    try:
        yield ident
    finally:
        subprocess.run(["docker", "rm", "-f", ident], check=True, stdout=subprocess.DEVNULL, timeout=30)


def await_response(url, matches):
    until = time.monotonic() + 90
    while True:
        try:
            body, _ = request(url, 200)
            if matches(body):
                return
        except (OSError, AssertionError, http.client.HTTPException):
            pass
        if time.monotonic() > until:
            raise TimeoutError("Expected Loki response did not arrive")
        time.sleep(0.5)


def main():
    guide = (ROOT / "docs/observability.md").read_text(encoding="utf-8")
    config = guide.split("```alloy\n", 1)[1].split("```", 1)[0]
    trace_id = secrets.token_hex(16)
    event = {"level": "INFO", "fields": {"service": "catalog", "event": "http",
             "trace_id": trace_id, "request_id": secrets.token_hex(8), "route": "/people/{user}", "status": 200}}
    query = guide.split("search Grafana Explore with `", 1)[1].split("`", 1)[0].replace("<trace-id>", trace_id)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / "rustra.alloy").write_text(config, encoding="utf-8")
        (folder / "access.jsonl").write_text(json.dumps(event) + "\n", encoding="utf-8")
        with container("-p", "127.0.0.1::3100", "grafana/loki:3.5.7",
                       "-config.file=/etc/loki/local-config.yaml", "-reporting.enabled=false") as loki:
            addr = subprocess.check_output(["docker", "port", loki, "3100/tcp"], text=True, timeout=15)
            base = "http://127.0.0.1:" + str(int(addr.rsplit(":", 1)[1]))
            await_response(base + "/ready", lambda _: True)
            with container("--network", "container:" + loki,
                           "--mount", f"type=bind,source={folder},target=/var/log/rustra,readonly",
                           "grafana/alloy:v1.11.3", "run", "--disable-reporting", "--storage.path=/tmp/alloy",
                           "/var/log/rustra/rustra.alloy"):
                def matches(body):
                    results = json.loads(body)["data"]["result"]
                    return any(s["stream"].get("service") == "catalog" and
                               any(json.loads(line) == event for _, line in s["values"]) for s in results)

                await_response(base + "/loki/api/v1/query_range?" + urlencode({"query": query}), matches)
                print("Alloy shipped the sample JSON line and Loki returned it through the documented trace filter")


if __name__ == "__main__":
    main()
