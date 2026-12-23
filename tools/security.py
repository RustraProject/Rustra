"""Exercise Rustra with a fresh, loopback-only Keycloak realm and synthetic identities."""
from contextlib import contextmanager
from html.parser import HTMLParser
import base64
import http.client
import http.cookiejar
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

from cli import APPS, rustra, serve

ROOT = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""
BIN = ROOT / "target/debug" / ("secure" + SUFFIX)
IMAGE = "quay.io/keycloak/keycloak:26.4.7"
PROTOCOL = "/protocol/openid-connect"
A = "/tenants/a/records"
B = "/tenants/b/records"


class StopRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def request(url, expected, method="GET", headers=None, data=None, jar=None):
    handlers = [urllib.request.ProxyHandler({}), StopRedirect()]
    if jar is not None:
        handlers.append(urllib.request.HTTPCookieProcessor(jar))
    req = urllib.request.Request(url, data=data, method=method, headers=headers or {})
    try:
        response = urllib.request.build_opener(*handlers).open(req, timeout=15)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        payload = response.read()
        if response.status != expected:
            path = urllib.parse.urlsplit(url).path
            raise AssertionError(f"{method} {path} expected {expected}, received {response.status}")
        return payload, response.headers


def form(url, params, expected=200, jar=None):
    return request(url, expected, "POST", {"Content-Type": "application/x-www-form-urlencoded"},
                   urllib.parse.urlencode(params).encode(), jar)


def access(issuer, name, secret):
    raw, _ = form(issuer + PROTOCOL + "/token", {"client_id": name, "client_secret": secret,
                                                 "grant_type": "client_credentials"})
    return json.loads(raw)["access_token"]


def jwt_part(token, index):
    """Inspect data minted by our own test provider to verify fixture setup only."""
    part = token.split(".")[index]
    return json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))


@contextmanager
def realm():
    secret = secrets.token_urlsafe(32)
    env = dict(os.environ, KC_BOOTSTRAP_ADMIN_CLIENT_ID="setup", KC_BOOTSTRAP_ADMIN_CLIENT_SECRET=secret)
    container = subprocess.check_output(
        ["docker", "run", "--rm", "-d", "-p", "127.0.0.1::8080", "-e", "KC_BOOTSTRAP_ADMIN_CLIENT_ID",
         "-e", "KC_BOOTSTRAP_ADMIN_CLIENT_SECRET", IMAGE, "start-dev"],
        env=env, text=True, timeout=300
    ).strip()
    try:
        port = subprocess.check_output(["docker", "port", container, "8080/tcp"], text=True, timeout=15)
        base = "http://127.0.0.1:" + str(int(port.strip().rsplit(":", 1)[1]))
        until = time.monotonic() + 180
        while True:
            try:
                request(base + "/realms/master/.well-known/openid-configuration", 200)
                break
            except (OSError, AssertionError, http.client.HTTPException):
                if time.monotonic() > until:
                    raise TimeoutError("Keycloak did not become ready") from None
                time.sleep(1)

        def admin(path, method="GET", data=None, status=200):
            token = access(base + "/realms/master", "setup", secret)
            raw, h = request(base + "/admin/realms" + path, status, method,
                             {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
                             None if data is None else json.dumps(data).encode())
            if raw:
                return json.loads(raw)
            return h.get("Location", "").split("/")[-1]

        admin("", "POST", {"realm": "rustra", "enabled": True, "sslRequired": "none",
                           "accessTokenLifespan": 600, "defaultSignatureAlgorithm": "RS256"}, 201)
        print("Isolated Keycloak realm ready", flush=True)
        yield base + "/realms/rustra", admin
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=True, stdout=subprocess.DEVNULL, timeout=45)


def configure(admin, app, secret, password):
    api = admin("/rustra/clients", "POST", {"clientId": "rustra-api", "bearerOnly": True}, 201)
    admin(f"/rustra/clients/{api}/roles", "POST", {"name": "writer"}, 201)
    writer = admin(f"/rustra/clients/{api}/roles/writer")
    scope = admin("/rustra/client-scopes", "POST", {
        "name": "records", "protocol": "openid-connect", "attributes": {"include.in.token.scope": "true"}
    }, 201)

    generated_scope = admin("/rustra/client-scopes", "POST", {
        "name": "rustra.access", "protocol": "openid-connect", "attributes": {"include.in.token.scope": "true"}
    }, 201)

    def grant(user):
        admin(f"/rustra/users/{user}/role-mappings/clients/{api}", "POST", [writer], 204)

    def client(name, tenant="a", audience="rustra-api", write=False, scoped=True, ttl=600):
        browser = name == "browser"
        data = {
            "clientId": name, "secret": secret, "publicClient": False, "protocol": "openid-connect",
            "serviceAccountsEnabled": not browser, "standardFlowEnabled": browser,
            "directAccessGrantsEnabled": False, "fullScopeAllowed": True,
            "attributes": {"access.token.lifespan": str(ttl)},
            "protocolMappers": [
                {"name": "audience", "protocol": "openid-connect", "protocolMapper": "oidc-audience-mapper",
                 "config": {"included.custom.audience": audience, "access.token.claim": "true"}},
                {"name": "tenant", "protocol": "openid-connect", "protocolMapper": "oidc-hardcoded-claim-mapper",
                 "config": {"claim.name": "tenant", "claim.value": tenant, "jsonType.label": "String",
                            "access.token.claim": "true"}}
            ]
        }
        if browser:
            data["redirectUris"] = [app + "/auth/callback"]
            data["attributes"]["pkce.code.challenge.method"] = "S256"
        key = admin("/rustra/clients", "POST", data, 201)
        if scoped:
            admin(f"/rustra/clients/{key}/default-client-scopes/{scope}", "PUT", None, 204)
        if name == "generated":
            admin(f"/rustra/clients/{key}/default-client-scopes/{generated_scope}", "PUT", None, 204)
        if write:
            grant(admin(f"/rustra/clients/{key}/service-account-user")["id"])

    client("generated", write=True)
    client("alice", write=True)
    client("bob", tenant="b", write=True)
    client("reader")
    client("no-scope", scoped=False)
    client("wrong-audience", audience="different-api")
    client("short-life", ttl=3)
    client("browser")
    user = admin("/rustra/users", "POST", {
        "username": "sample", "enabled": True, "firstName": "Test", "lastName": "Person",
        "email": "sample@example.test", "emailVerified": True,
        "credentials": [{"type": "password", "value": password, "temporary": False}]
    }, 201)
    grant(user)


@contextmanager
def service(issuer, secret, limit=120):
    env = dict(os.environ, RUSTRA_TEST_ISSUER=issuer, RUSTRA_TEST_CLIENT_SECRET=secret, RUSTRA_TEST_LIMIT=str(limit))
    with tempfile.TemporaryFile() as logs:
        proc = subprocess.Popen([BIN], cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=logs)
        try:
            lines = queue.Queue()
            threading.Thread(target=lambda: lines.put(proc.stdout.readline()), daemon=True).start()
            line = lines.get(timeout=40).decode().strip()
            if not line.startswith("Listening on 127.0.0.1:"):
                raise RuntimeError("Secure service failed during discovery or startup")
            yield "http://" + line.split()[-1], logs
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=15)
            proc.stdout.close()


def bearer(token):
    return {"Authorization": "Bearer " + token}


def write(app, path, headers, name, status=201):
    payload = json.dumps({"name": name}).encode()
    return request(app + path, status, "POST", dict(headers, **{"Content-Type": "application/json"}), payload)


class LoginPage(HTMLParser):
    action = None

    def handle_starttag(self, tag, attrs):
        if tag == "form" and dict(attrs).get("id") == "kc-form-login":
            self.action = dict(attrs)["action"]


def login(app, issuer, password):
    jar = http.cookiejar.CookieJar()
    _, start = request(app + "/auth/login", 303)
    target = start["Location"]
    assert target.startswith(issuer + PROTOCOL + "/auth?")
    assert "code_challenge_method=S256" in target and "nonce=" in target and "state=" in target
    assert "SameSite=Lax" in start["Set-Cookie"]
    flow = start["Set-Cookie"].split(";", 1)[0]
    page, _ = request(target, 200, jar=jar)
    parser = LoginPage()
    parser.feed(page.decode())
    assert parser.action and parser.action.startswith(issuer + "/login-actions/")
    provider = urllib.parse.urlsplit(issuer)
    # Keycloak marks loopback cookies Secure. CookieJar does not implement browsers' loopback exception.
    if provider.hostname != "127.0.0.1" or not parser.action.startswith(issuer + "/login-actions/"):
        raise ValueError("Unexpected provider destination")
    cookies = "; ".join(c.name + "=" + c.value for c in jar if c.domain == provider.hostname)
    credentials = urllib.parse.urlencode({"username": "sample", "password": password}).encode()
    _, response = request(parser.action, 302, "POST", {
        "Content-Type": "application/x-www-form-urlencoded", "Accept": "text/html",
        "Origin": f"{provider.scheme}://{provider.netloc}", "Referer": target, "Cookie": cookies
    }, credentials, jar)
    callback = response["Location"]
    assert callback.startswith(app + "/auth/callback?")
    request(callback, 401)
    _, second = request(app + "/auth/login", 303)
    other_flow = second["Set-Cookie"].split(";", 1)[0]
    request(callback, 401, headers={"Cookie": other_flow})
    # The fixture passes Secure cookies explicitly on its isolated HTTP loopback transport.
    raw, headers = request(callback, 200, headers={"Cookie": flow})
    request(callback, 401, headers={"Cookie": flow})
    session = next(x for x in headers.get_all("Set-Cookie") if x.startswith("__Host-rustra="))
    for flag in ("Secure", "HttpOnly", "SameSite=Strict", "Path=/", "Max-Age="):
        assert flag in session
    assert "Domain=" not in session and headers["Cache-Control"] == "no-store"
    cookie = session.split(";", 1)[0]
    csrf = json.loads(raw)["csrf"]
    h = {"Cookie": cookie, "Origin": app}
    assert json.loads(request(app + "/auth/session", 200, headers=h)[0])["csrf"] == csrf
    h["Idempotency-Key"] = secrets.token_hex(16)
    write(app, A, h, "missing", 403)
    h["X-CSRF-Token"] = "invalid"
    write(app, A, h, "invalid", 403)
    h["X-CSRF-Token"] = csrf
    write(app, A, {k: v for k, v in h.items() if k != "Origin"}, "missing origin", 403)
    write(app, A, h, "browser")
    request(app + "/auth/logout", 403, "POST", {"Cookie": cookie, "Origin": app})
    _, logout = request(app + "/auth/logout", 204, "POST", h)
    assert "Max-Age=0" in logout["Set-Cookie"]
    request(app + A, 401, headers=h)
    print("OIDC login, single-use state, CSRF, secure cookies and logout passed", flush=True)
    return [cookie, csrf, flow, callback.split("code=")[-1]]


def exercise(app, issuer, admin, secret, password, logs):
    configure(admin, app, secret, password)
    tokens = {name: access(issuer, name, secret) for name in
              ("alice", "bob", "reader", "no-scope", "wrong-audience", "short-life")}
    alice = bearer(tokens["alice"])
    bob = bearer(tokens["bob"])
    body, headers = request(app + A, 401)
    assert json.loads(body)["code"] == "unauthorized" and headers["WWW-Authenticate"] == "Bearer"
    request(app + A, 401, headers=bearer("invalid"))
    # A corrupted signature must fail even with a known signing key and valid claims.
    parts = tokens["alice"].split(".")
    parts[2] = ("A" if parts[2][0] != "A" else "B") + parts[2][1:]
    request(app + A, 401, headers=bearer(".".join(parts)))
    request(app + A, 401, headers=bearer(tokens["wrong-audience"]))
    request(app + A, 403, headers=bearer(tokens["no-scope"]))
    request(app + "/manage", 401)
    request(app + "/manage", 403, headers=alice)
    request(app + "/openapi.json", 401)
    request(app + "/openapi.json", 403, headers=bearer(tokens["reader"]))
    spec = json.loads(request(app + "/openapi.json", 200, headers=alice)[0])
    operation = spec["paths"]["/tenants/{tenant}/records"]["post"]
    assert operation["security"] == [{"bearerAuth": []}, {"sessionCookie": []}]
    assert operation["x-rustra-policy"]["roles"] == ["writer"]
    sub = jwt_part(tokens["alice"], 1)["sub"]
    request(app + "/profile/" + sub, 200, headers=alice)
    request(app + "/profile/" + sub, 403, headers=bob)
    write(app, A, bearer(tokens["reader"]), "refused", 403)
    write(app, A, alice, "missing key", 400)
    write(app, B, alice, "refused", 403)
    marker = secrets.token_hex(18)
    ha = dict(alice, **{"Idempotency-Key": marker})
    write(app, A, ha, marker)
    write(app, A, ha, marker, 409)
    write(app, B, dict(bob, **{"Idempotency-Key": marker}), "other")
    request(app + B, 403, headers=alice)
    request(app + A, 403, headers=bob)
    assert json.loads(request(app + A, 200, headers=alice)[0]) == [marker]
    assert json.loads(request(app + B, 200, headers=bob)[0]) == ["other"]
    oversized = dict(alice, **{"Idempotency-Key": secrets.token_hex(16)})
    write(app, A, oversized, "x" * 9000, 413)
    request(app + A + "?password=" + marker, 403, headers=dict(alice, Origin="https://invalid.example"))
    _, cors = request(app + A, 200, headers=dict(alice, Origin="https://ui.example"))
    assert cors["Access-Control-Allow-Origin"] == "https://ui.example"
    preflight = {"Origin": "https://ui.example", "Access-Control-Request-Method": "POST",
                 "Access-Control-Request-Headers": "content-type, x-csrf-token"}
    request(app + A, 204, "OPTIONS", preflight)
    request(app + "/manage", 403, "OPTIONS", preflight)
    request(app + A, 403, "OPTIONS", dict(preflight, **{"Access-Control-Request-Headers": "x-custom"}))
    print("Bearer, role, scope, audience, owner, tenant, replay, OpenAPI and CORS passed", flush=True)
    until = jwt_part(tokens["short-life"], 1)["exp"]
    assert until < time.time() + 10
    time.sleep(max(0, until - time.time() + 1))
    request(app + A, 401, headers=bearer(tokens["short-life"]))
    admin("/rustra/components", "POST", {
        "name": "replacement", "providerId": "rsa-generated", "providerType": "org.keycloak.keys.KeyProvider",
        "parentId": admin("/rustra")["id"],
        "config": {"priority": ["200"], "enabled": ["true"], "active": ["true"], "keySize": ["2048"]}
    }, 201)
    fresh = access(issuer, "alice", secret)
    assert jwt_part(fresh, 0)["kid"] != jwt_part(tokens["alice"], 0)["kid"]
    request(app + A, 200, headers=bearer(fresh))
    request(app + A, 200, headers=alice)
    print("Expiry and Keycloak signing-key rotation passed", flush=True)
    private = login(app, issuer, password)
    logs.seek(0)
    audit = logs.read().decode()
    events = [json.loads(line) for line in audit.splitlines()]
    assert {"allowed", "unauthenticated", "forbidden", "duplicate", "csrf", "logout", "bad_origin"} <= {
        row["decision"] for row in events}
    for sensitive in [secret, password, marker, *tokens.values(), fresh, *private]:
        assert sensitive not in audit
    print("Structured audit and redaction passed", flush=True)


@contextmanager
def generated_project():
    env = dict(os.environ, CARGO_TARGET_DIR=str(APPS), CARGO_PROFILE_DEV_DEBUG="0")
    with tempfile.TemporaryDirectory(prefix="Rustra امنیت ", dir=ROOT / "target") as tmp:
        parent = Path(tmp)
        app = parent / "auth-demo"
        rustra(parent, env, "new", app.name, "--auth", "oidc", "--openapi")
        rustra(app, env, "generate", "resource", "product")
        for task in ("test", "build"):
            subprocess.run(["cargo", task, "--quiet"], cwd=app, env=env, check=True, timeout=1200)
        yield app, env


def test_generated(project, issuer, secret):
    app, env = project
    env.update(RUSTRA_OIDC_ISSUER=issuer, RUSTRA_OIDC_AUDIENCE="rustra-api", RUSTRA_TEST_OIDC_LOOPBACK="1")
    rustra(app, env, "doctor")
    with serve(APPS / "debug" / ("auth-demo" + SUFFIX), app, env) as base:
        request(base + "/hello", 401)
        request(base + "/hello", 403, headers=bearer(access(issuer, "reader", secret)))
        h = bearer(access(issuer, "generated", secret))
        request(base + "/hello", 200, headers=h)
        request(base + "/openapi.json", 403, headers=h)
        write(base, "/products", h, "Desk")
        assert json.loads(request(base + "/products", 200, headers=h)[0]) == [{"name": "Desk", "id": 1}]
    print("Generated OIDC service, private docs and authorized resource passed", flush=True)


def main():
    for package in ("secure", "rustra-cli"):
        subprocess.run(["cargo", "build", "--locked", "-p", package, "--target-dir", ROOT / "target"],
                       check=True, cwd=ROOT, timeout=1200)
    secret, password = secrets.token_urlsafe(32), secrets.token_urlsafe(32)
    with generated_project() as project, realm() as (issuer, admin):
        with service(issuer, secret) as (app, logs):
            exercise(app, issuer, admin, secret, password, logs)
        with service(issuer, secret, limit=2) as (app, _):
            for i, status in enumerate([401, 401, 429]):
                _, headers = request(app + A, status, headers={"X-Forwarded-For": f"192.0.2.{i+1}"})
            assert int(headers["Retry-After"]) > 0
            print("429 and untrusted forwarding headers passed", flush=True)
        test_generated(project, issuer, secret)


if __name__ == "__main__":
    main()
