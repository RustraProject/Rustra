# Protecting Rustra services

Enable the optional `security` feature on the local `rustra` crate. Add `openapi` for P08 contracts. [The runnable example](../examples/secure/src/main.rs) pairs the API with an isolated Keycloak realm. Run `python -B tools/security.py` from the workspace with Cargo, Python 3 and Docker available. The script starts and removes its own identity provider and services. Its ephemeral accounts and loopback HTTP exceptions are for testing only.

## Protect a complete router

```rust
use rustra::{
    security::{Security, authorization::Policy, oauth2::Authority},
    web::{Router, http::Method},
};

async fn secured(router: Router, issuer: &str, audience: &str)
    -> Result<Router, rustra::security::Error>
{
    let provider = Authority::discover(issuer, audience).await?;
    let read = Policy::authenticated().scope("records").tenant("tenant");
    let write = read.clone().role("writer").once();
    Ok(Security::new(provider)
        .allow(Method::GET, "/tenants/{tenant}/records", read)?
        .allow(Method::POST, "/tenants/{tenant}/records", write)?
        .protect(router, 8192))
}
```

Wrap the router after registering all private operations, including management and API documentation. Routes merged outside the returned router are outside the guard. Policies use the matched Axum route template and the exact method. HEAD needs its own permission. The default is closed. Anonymous requests get 401 with a Bearer challenge. An authenticated identity without a matching grant gets 403. The inner P05 boundary applies the configured body limit and converts errors into safe responses.

`Policy::authenticated()` explicitly permits any verified identity. Each additional role, scope, tenant, owner or custom predicate must pass. An owner parameter is compared with the subject. Tenant checks compare the decoded path parameter with the signed tenant claim. Use `axum::Extension<Identity>` in handlers. Bind storage reads and writes to that identity's tenant. Route checks alone do not filter arbitrary database queries. Keep custom predicates synchronous and use a handler or service for asynchronous record lookups.

Use `authorization::schemes(true)` as the OpenAPI components' security schemes and decorate operations with `policy.describe(metadata, true)` when offering browser sessions. Pass false for a bearer-only API. The example uses the same policy for enforcement and descriptive metadata. The application must enforce the policy regardless of what a caller knows about the contract. P08's lightweight client generator still has its original parameter restrictions. Configure credentials on the calling transport.

## Configure the issuer

Use a fixed HTTPS issuer URL without a trailing slash and a nonempty resource audience. Discovery requires an exact issuer match. This profile requires authorization, token and key endpoints on the issuer origin. Provider HTTP requests disable redirects, use an eight-second timeout and avoid ambient proxies. Discovery and JWKS documents are limited to 512 KiB. See [OpenID Connect Discovery](https://openid.net/specs/openid-connect-discovery-1_0.html), [Keycloak endpoints](https://www.keycloak.org/securing-apps/oidc-layers) and [the JWT verifier](https://docs.rs/jsonwebtoken/12.0.0/jsonwebtoken/).

The resource server accepts a single Authorization bearer credential. A named RSA signing key and RS256 signature are required. The server verifies issuer, audience, issued-at, expiry, subject and nbf when present. Time checks have no grace period, so keep clocks synchronized. Keycloak access tokens carry the Bearer payload type. Access-token JWTs may use an at+jwt header. ID tokens cannot replace access tokens. The profile follows the token separation and algorithm checks in [RFC 8725](https://www.rfc-editor.org/rfc/rfc8725.html) and uses [jsonwebtoken validation](https://docs.rs/jsonwebtoken/12.0.0/jsonwebtoken/struct.Validation.html).

Map API roles to `resource_access[<audience>].roles`, scopes to the space-separated `scope` claim and an optional tenant key to `tenant`. Roles on other clients are ignored. Configure the provider to issue the API audience explicitly. Keys refresh after five minutes or on an unknown key ID. Concurrent refreshes share a lock. Refresh attempts are throttled for two seconds. A retired key can remain usable until the next successful refresh or cache expiry. Expired key snapshots are never used after a failed refresh. Signature verification uses at most 16 concurrent blocking workers per provider. See [Keycloak key management](https://www.keycloak.org/docs/latest/server_admin/index.html).

## Browser login and local logout

Configure a confidential OIDC client with an exact HTTPS callback at `/auth/callback`. Pass a client ID, secret from a secret store and the callback URL to `oidc::Browser::new`. Attach the client with `Security::browser` and explicitly allow the browser application's origin with `origins(Origins::default().allow(origin)?)`. Reserve the four paths below for the middleware. The default API has no browser endpoints.

1. Navigate to `GET /auth/login`. The client generates state, a nonce and an S256 PKCE challenge and binds them to a five-minute, host-only flow cookie. This implements the authorization code pattern described in [RFC 9700](https://www.rfc-editor.org/rfc/rfc9700.html).
2. The issuer returns to `GET /auth/callback`. The server consumes the flow once, checks state, redeems the code and verifies the ID token and nonce. The confidential client uses `client_secret_basic` and PKCE S256. Only RS256 ID tokens with the client as their sole audience are accepted. The authorized party, access-token hash and code hash must match when present. The access token is verified separately against the API audience and must represent the same subject. See [OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html).
3. The response sets an opaque `__Host-rustra` cookie with Secure, HttpOnly, SameSite=Strict and Path=/. The initial flow cookie uses SameSite=Lax for the redirect. Sessions rotate at sign-in and expire after at most 30 minutes or at access-token expiry, whichever comes first. The callback and `GET /auth/session` return the synchronizer token in the JSON field `csrf`. Use HTTPS and keep the value out of URLs and logs.
4. Send that value in `X-CSRF-Token` with an allowed Origin on unsafe cookie requests. A missing or mismatched value yields 403. Never send bearer and session credentials together. `POST /auth/logout` requires the same protections. It deletes the local session and expires the cookie. The provider SSO session and independently issued bearer credentials retain their own lifetimes. See [OWASP session management](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html) and [CSRF guidance](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html).

## Operational limits

- Origins are exact, including scheme and port. Browser preflights require a registered operation and a subset of Authorization, Content-Type, X-CSRF-Token and Idempotency-Key. Foreign origins are rejected. Requests without Origin may use bearer authentication.
- The default is 120 requests per TCP peer per fixed 60-second window. Supply `rate_limit::Limits::new` to configure the budget. The server supplies Axum ConnectInfo from its socket. A custom transport without peer information shares a fallback bucket. Forwarded addresses are ignored unless the direct peer is explicitly configured with `trust_proxy`. Only the rightmost X-Forwarded-For address is used. Configure the trusted proxy to overwrite or append the real immediate caller.
- A policy with `once()` requires a printable ASCII Idempotency-Key of 1–128 bytes. One attempt per subject, tenant, method, route template and key is admitted for five minutes. Reuse returns 409. Even an attempt that later fails consumes its reservation. This guards duplicate execution and does not provide durable transaction or response replay.
- Policy decisions use typed events in `audit::Audit`. Register an application sink using `Security::audit`. The in-memory journal retains up to 1024 events. Sink callbacks should be fast and nonblocking. Events contain time, decision, status and an optional registered template. Never log raw request URLs, headers, credentials, login codes or CSRF tokens in upstream logs. See [OWASP logging guidance](https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html).
- State is process-local. There are limits of 1024 pending logins, 4096 active sessions and 8192 entries per admission table. Saturated tables reject new entries. Restarts clear state. Multiple replicas require coordinated state for cluster-wide rate limits, revocation and duplicate suppression.

For generated bearer services see [the CLI guide](cli.md). For design choices see [ADR 0006](adr/0006-security.md).
