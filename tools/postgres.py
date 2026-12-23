"""Exercise an isolated service. Requires Python 3, Cargo and local Docker."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import secrets
import subprocess
import time
from urllib.parse import quote, urlunsplit

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = ROOT / "examples" / "postgres-contract"


def run(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, check=True, **kwargs)


def loopback_url(scheme, port, user, password, path="", query=""):
    """Build a test-only URL with a fixed host and encoded, per-run credentials."""
    if not password or not 1 <= port <= 65535:
        raise ValueError("Invalid fixture settings")
    auth = quote(user, safe="") + ":" + quote(password, safe="")
    return urlunsplit((scheme, f"{auth}@127.0.0.1:{port}", path, query, ""))


@contextmanager
def temporary_postgres():
    secret = secrets.token_hex(24)
    env = dict(os.environ, POSTGRES_PASSWORD=secret)
    container = run(
        "docker", "run", "--rm", "-d", "-p", "127.0.0.1::5432",
        "-e", "POSTGRES_PASSWORD", "-e", "POSTGRES_DB=rustra",
        "postgres:17.12", env=env, stdout=subprocess.PIPE, text=True
    ).stdout.strip()
    try:
        until = time.monotonic() + 60
        while subprocess.run(
            ["docker", "exec", container, "pg_isready", "-h", "127.0.0.1", "-U", "postgres", "-d", "rustra"],
            stdout=subprocess.DEVNULL, timeout=5
        ).returncode:
            if time.monotonic() > until:
                raise TimeoutError("Temporary PostgreSQL did not become ready")
            time.sleep(0.25)
        port = int(run("docker", "port", container, "5432/tcp", stdout=subprocess.PIPE, text=True).stdout.strip().rsplit(":", 1)[1])
        base = loopback_url("postgres", port, "postgres", secret)
        env.pop("POSTGRES_PASSWORD")
        env.pop("DATABASE_URL", None)
        env.pop("SQLX_OFFLINE_DIR", None)
        env["SQLX_OFFLINE"] = "true"
        yield container, base, env
    finally:
        run("docker", "rm", "-f", container, stdout=subprocess.DEVNULL, timeout=30)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--prepare", action="store_true", help="Regenerate offline SQLx metadata")
    args = parser.parse_args()
    with temporary_postgres() as (container, base, env):
        if args.prepare:
            # Compile against a separate schema so the contract always starts empty.
            for script in sorted((PACKAGE / "migrations").glob("*.sql")):
                run("docker", "exec", "-i", container, "psql", "-X", "-U", "postgres",
                    "-d", "postgres", "-v", "ON_ERROR_STOP=1", input=script.read_bytes())
            cache = PACKAGE / ".sqlx"
            cache.mkdir(exist_ok=True)
            env.update(SQLX_OFFLINE="false", SQLX_OFFLINE_DIR=str(cache), DATABASE_URL=base + "/postgres")
        run("cargo", "build", "--locked", "-p", "postgres-contract", env=env, timeout=900)
        env.pop("DATABASE_URL", None)
        env["RUSTRA_TEST_DATABASE_URL"] = base + "/rustra"
        binary = "postgres-contract.exe" if os.name == "nt" else "postgres-contract"
        run(str(ROOT / "target" / "debug" / binary), env=env, timeout=60)


if __name__ == "__main__":
    main()
