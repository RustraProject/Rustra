"""Exercise the combined P09.02 generator with a real database, Redis and an isolated issuer."""
import argparse
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile

import cli
from cli import APPS, EXE, rustra, serve, sql
from postgres import ROOT, temporary_postgres
from security import access, bearer, configure, realm, request, write
from storage import TARGET, docker, temporary_engine


def prepare(parent, env):
    args = ["new", "user-service", "--database", "postgres", "--cache", "redis", "--auth", "oidc",
            "--openapi", "--docker"]
    app = parent / "user-service"
    rustra(parent, env, *args, "--dry-run")
    assert not app.exists()
    rustra(parent, env, *args)
    assert (app / "Dockerfile").exists()
    assert "redis" in (app / "Cargo.container.toml").read_text(encoding="utf-8")
    keys = ["DATABASE_URL", "REDIS_URL", "RUSTRA_OIDC_ISSUER", "RUSTRA_OIDC_AUDIENCE"]
    assert not rustra(app, env, "doctor")["errors"]
    (app / ".env").rename(app / ".env.saved")
    bad = rustra(app, env, "doctor", expected=1)
    (app / ".env.saved").rename(app / ".env")
    assert all(key in json.dumps(bad) for key in keys)
    for kind, name in [("module", "user"), ("controller", "user"), ("service", "user"),
                       ("repository", "user"), ("entity", "user"), ("migration", "create_users"),
                       ("resource", "product"), ("test", "payment")]:
        rustra(app, env, "generate", kind, name)
        repeat = rustra(app, env, "generate", kind, name)
        assert all(f["action"] == "unchanged" for f in repeat["files"])
    rustra(app, env, "api", "export")
    contract = json.loads((app / "api/openapi.json").read_bytes())
    assert contract["paths"]["/products"]["post"]["x-rustra-policy"]["roles"] == ["writer"]
    return app


def check_private_spec(app, env, url, issuer, admin, secret):
    api = admin("/rustra/clients?clientId=rustra-api")[0]["id"]
    client = admin("/rustra/clients?clientId=generated")[0]["id"]
    account = admin(f"/rustra/clients/{client}/service-account-user")["id"]
    admin(f"/rustra/clients/{api}/roles", "POST", {"name": "docs"}, 201)
    docs = admin(f"/rustra/clients/{api}/roles/docs")
    admin(f"/rustra/users/{account}/role-mappings/clients/{api}", "POST", [docs], 204)
    authorized = bearer(access(issuer, "generated", secret))
    body = request(url + "/openapi.json", 200, headers=authorized)[0]
    assert json.loads(body) == json.loads((app / "api/openapi.json").read_bytes())
    (app / "api/live.json").write_bytes(body)
    rustra(app, env, "api", "check", "--baseline", "api/openapi.json", "--current", "api/live.json")
    print("Authorized HTTP contract matches the exported OpenAPI document", flush=True)


def exercise(app, env, image):
    binary = APPS / "debug" / ("user-service" + EXE)
    with temporary_postgres() as (pg, base, _), temporary_engine("redis") as (cache, redis), realm() as (issuer, admin):
        secret = secrets.token_urlsafe(32)
        configure(admin, "http://127.0.0.1:8080", secret, secrets.token_urlsafe(32))
        env.update(DATABASE_URL=base + "/rustra", REDIS_URL=redis, RUSTRA_OIDC_ISSUER=issuer,
                   RUSTRA_OIDC_AUDIENCE="rustra-api", RUSTRA_TEST_OIDC_LOOPBACK="1")
        for args in [["inspect"], ["dependencies"], ["routes"], ["doctor"], ["architecture", "check"]]:
            report = rustra(app, env, *args)
            assert not report["errors"]
            assert redis not in json.dumps(report) and base not in json.dumps(report)
        subprocess.run([binary, "--migrate"], cwd=app, env=env, check=True, timeout=30)
        if image:
            container_env = dict(os.environ, DATABASE_URL=base.split("@")[0] + "@127.0.0.1:5432/rustra")
            subprocess.run(["docker", "run", "--rm", "--network", "container:" + pg, "-e", "DATABASE_URL",
                            image, "--migrate"], env=container_env, timeout=60, check=True)
            print("Generated image ran migrations against the same disposable database", flush=True)
        with serve(binary, app, env) as url:
            request(url + "/products", 401)
            request(url + "/products", 403, headers=bearer(access(issuer, "reader", secret)))
            writer = bearer(access(issuer, "generated", secret))
            request(url + "/openapi.json", 403, headers=writer)
            check_private_spec(app, env, url, issuer, admin, secret)
            key = "rustra:{user-service:product.list}"

            def products():
                return json.loads(request(url + "/products", 200, headers=writer)[0])

            def cached():
                return docker("exec", cache, "redis-cli", "--raw", "GET", key)

            assert cached() == ""
            assert products() == []
            assert cached() == "[]"
            assert 0 < int(docker("exec", cache, "redis-cli", "PTTL", key)) <= 30000
            write(url, "/products", writer, "Desk")
            assert cached() == ""
            assert sql(pg, "SELECT name FROM products") == b"Desk\n"
            assert products() == [{"id": 1, "name": "Desk"}]
            assert json.loads(cached()) == products()
            write(url, "/products", writer, "  ", 422)
            assert json.loads(cached()) == [{"id": 1, "name": "Desk"}]
            docker("exec", cache, "redis-cli", "SET", key, "invalid-json", "EX", "30")
            assert products() == [{"id": 1, "name": "Desk"}]
            assert cached() == ""
            assert products() == [{"id": 1, "name": "Desk"}]
            assert json.loads(cached()) == products()
            docker("pause", cache)
            try:
                write(url, "/products", writer, "Chair")
                assert len(products()) == 2
            finally:
                docker("unpause", cache)
            assert len(products()) == 2
            assert len(json.loads(cached())) == 2
            request(url + "/products", 401)
            print("P09.02 OIDC, PostgreSQL, Redis TTL, invalidation, fallback, recovery and private API passed")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", action="store_true", help="Build and start the generated release image")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "-p", "rustra-cli"], cwd=ROOT, timeout=1200, check=True)
    cli.CLI = TARGET / "debug" / ("rustra" + EXE)
    env = dict(os.environ, CARGO_TARGET_DIR=str(APPS), CARGO_PROFILE_DEV_DEBUG="0")
    for key in ("DATABASE_URL", "REDIS_URL", "RUSTRA_OIDC_ISSUER", "RUSTRA_OIDC_AUDIENCE"):
        env.pop(key, None)
    with tempfile.TemporaryDirectory(prefix="Rustra آزمون ترکیبی ", dir=ROOT / "target") as tmp:
        parent = Path(tmp)
        app = prepare(parent, env)
        for task in ("test", "build"):
            subprocess.run(["cargo", task, "--quiet"], cwd=app, env=env, check=True, timeout=1500)
        image = None
        if args.image:
            iid = parent / "image-id"
            subprocess.run(["docker", "buildx", "build", "--load", "--iidfile", iid, "--build-context",
                            "framework=.", app], cwd=ROOT, timeout=1800, check=True)
            image = iid.read_text().strip()
        exercise(app, env, image)


if __name__ == "__main__":
    main()
