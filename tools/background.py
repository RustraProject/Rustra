"""P15 process restart, isolated PostgreSQL, MinIO and SMTP capture."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import secrets
import smtplib
import subprocess
import time
from urllib.error import URLError
from urllib.request import build_opener, ProxyHandler

from postgres import ROOT, run, temporary_postgres

HTTP = build_opener(ProxyHandler({}))


# The mirror serves the exact linux/amd64 manifest from the original release.
# Select by daemon platform so remote Docker hosts use the correct architecture.
def minio_image():
    platform = run("docker", "version", "--format", "{{.Server.Os}}/{{.Server.Arch}}",
                   text=True, stdout=subprocess.PIPE, timeout=30).stdout.strip()
    if platform == "linux/amd64":
        return "dappros/minio@sha256:a1a8bd4ac40ad7881a245bab97323e18f971e4d4cba2c2007ec1bedd21cbaba2"
    return "minio/minio:RELEASE.2025-09-07T16-13-09Z"


@contextmanager
def service(image, ports, env, variables=(), command=()):
    args = ["docker", "run", "--rm", "-d"]
    for port in ports:
        args.extend(["-p", f"127.0.0.1::{port}"])
    for name in variables:
        args.extend(["-e", name])
    container = run(*args, image, *command, env=env, stdout=subprocess.PIPE, text=True).stdout.strip()
    try:
        yield [int(run("docker", "port", container, f"{p}/tcp", stdout=subprocess.PIPE,
                       text=True).stdout.strip().rsplit(":", 1)[1]) for p in ports]
    finally:
        run("docker", "rm", "-f", "-v", container, timeout=30, stdout=subprocess.DEVNULL)


def read(port, path):
    with HTTP.open(f"http://127.0.0.1:{port}{path}", timeout=3) as response:
        return response.read()


def ready(port, path):
    until = time.monotonic() + 60
    while time.monotonic() < until:
        try:
            read(port, path)
            return
        except (URLError, OSError):
            time.sleep(0.25)
    raise TimeoutError("Temporary service did not become ready")


def smtp_ready(port):
    until = time.monotonic() + 60
    while time.monotonic() < until:
        try:
            with smtplib.SMTP("127.0.0.1", port, local_hostname="localhost", timeout=5) as client:
                if client.noop()[0] == 250:
                    return
        except (smtplib.SMTPException, OSError):
            time.sleep(0.25)
    raise TimeoutError("SMTP sink did not become ready")


def main():
    run("cargo", "build", "--locked", "-p", "background", timeout=1200)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    binary = target / "debug" / ("background.exe" if os.name == "nt" else "background")
    keys = ("MINIO_ROOT_USER", "MINIO_ROOT_PASSWORD")
    minio = minio_image()
    with temporary_postgres() as (_, base, env):
        env.update({name: secrets.token_hex(16) for name in keys})
        env["RUSTRA_TEST_DATABASE_URL"] = base + "/rustra"
        with service(minio, [9000], env, keys, ["server", "/data"]) as (s3,), \
                service("axllent/mailpit:v1.27.8", [1025, 8025], env, command=["--smtp-disable-rdns"]) as (smtp, api):
            ready(s3, "/minio/health/ready")
            ready(api, "/api/v1/messages")
            smtp_ready(smtp)
            env.update(RUSTRA_S3_PORT=str(s3), RUSTRA_MAIL_PORT=str(smtp))
            interrupted = subprocess.run([binary, "start"], cwd=ROOT, timeout=90, env=env)
            if interrupted.returncode != 73:
                raise RuntimeError(f"Expected intentional job interruption, got {interrupted.returncode}")
            run(binary, "resume", env=env, timeout=180)
            messages = json.loads(read(api, "/api/v1/messages"))["messages"]
            if len(messages) != 1:
                raise AssertionError("Expected exactly one captured notification")
            message = messages[0]
            if (message["Subject"] != "خوش آمدید" or "Your report is ready." not in message["Snippet"]
                    or [r["Address"] for r in message["To"]] != ["reader@example.test"]):
                raise AssertionError("Unexpected captured recipient, locale or fallback body")
            print("one Mailpit capture with Persian subject and English fallback verified")


if __name__ == "__main__":
    main()
