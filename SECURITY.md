# Ranvier Security Guide

This document describes Ranvier's security model, recommended practices for production deployments, and how to report vulnerabilities.

## Security Model Overview

Ranvier is a library for typed, journaled business workflows — it orchestrates business logic through Transitions, Outcomes, and Schematics. Security enforcement is the application developer's responsibility, but Ranvier provides building blocks to make it straightforward:

| Layer | Mechanism | Crate |
|---|---|---|
| Authentication | `IamVerifier` trait, `AuthContext` | `ranvier-core` |
| Authorization | `BusAccessPolicy`, role-based `AuthContext` | `ranvier-core` |
| Audit | `AuditSink`, `AuditChain` (tamper-proof) | `ranvier-audit` |
| Data Protection | Redaction of exported telemetry attributes; the application protects its own data | `ranvier-observe` |
| HTTP Security | `CookieJar` (RFC 6265), error masking, RFC 7807 | `ranvier-http` |
| Observability | `Inspector` (Bearer auth, constant-time comparison) | `ranvier-inspector` |

## Inspector Roles and Principal Credentials

The Inspector checks a role sent in the `X-Ranvier-Role` header (`viewer`,
`operator`, `admin`). How far that role can be trusted depends on the
credential the request authenticated with.

- **Principal credentials (recommended, 0.54+).** Register each user or agent
  with `Inspector::with_principal_credential(principal, role, token)` or a
  JSON file named by `RANVIER_INSPECTOR_PRINCIPALS_FILE`
  (`[{"principal": "...", "role": "operator", "token": "..."}]`; tokens of at
  least 16 bytes, unique). A request may claim a role up to its credential's
  role; a higher claim gets 403 `role_exceeds_credential`, and no header means
  the credential's role. The Inspector sets `X-Ranvier-Principal` to the
  authenticated principal and removes any client-sent value. An unreadable or
  invalid credential file fails closed: authentication stays on and no token
  is accepted.
- **Shared token (`with_bearer_token`, development only).** The role is
  declared by the client and is not bound to the token: anyone holding it can
  claim any role, including `admin`, and no principal is recorded. Since 0.54
  production refuses it: the Inspector does not start in production without
  principal credentials (unless `allow_unauthenticated()` is acknowledged),
  and a request with the shared token gets 401 `shared_token_refused`.

Operator actions (0.54) need a principal credential, and those that record
a result or end a workflow wait for a second, non-agent principal to approve
them (`/api/v1/approvals`). Give operations agents an agent credential
(`Inspector::with_agent_credential`, or `"agent": true` in the credential
file): they can read and request, never apply or approve. Each applied
action is audited with requester and approver when the Axon has an
`AuditLogger`. Production serves the operations routes only with
`Inspector::with_ops_surface()`, which requires principal credentials.

Keep `operator` and `admin` for people and tools you would let change
workflow state.

See `docs/03_guides/inspector_production.md` in the documentation repository
for the full production setup.

## Authentication Patterns

### Transition-Based (Recommended)

Use `IamVerifier` to validate tokens inside a Transition:

<!-- docs-snippet
use ranvier_core::iam::{IamError, IamIdentity};
struct HttpRequest { authorization: String }
#[derive(Debug)]
enum AuthError { Unauthorized(IamError) }
struct JwtVerifier;
#[async_trait::async_trait]
impl ranvier_core::iam::IamVerifier for JwtVerifier {
    async fn verify(&self, token: &str) -> Result<IamIdentity, IamError> { todo!() }
}
fn extract_bearer(request: &HttpRequest) -> &str { &request.authorization }
-->

```rust
use ranvier_core::iam::{AuthContext, AuthScheme, IamVerifier};
use ranvier_core::prelude::*;

// Your application types: HttpRequest, AuthError, extract_bearer(), and
// JwtVerifier (your IamVerifier implementation, inserted into the Bus at startup).

#[derive(Clone)]
struct AuthTransition;

#[async_trait::async_trait]
impl Transition<HttpRequest, AuthContext> for AuthTransition {
    type Error = AuthError;
    type Resources = ();

    async fn run(
        &self,
        input: HttpRequest,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<AuthContext, Self::Error> {
        let verifier = bus.require::<JwtVerifier>();
        let token = extract_bearer(&input);
        match verifier.verify(token).await {
            Ok(identity) => Outcome::Next(AuthContext::new(
                identity.subject,
                identity.roles,
                AuthScheme::Bearer,
            )),
            Err(e) => Outcome::Fault(AuthError::Unauthorized(e)),
        }
    }
}
```

### Hyper Service Integration

When a tower layer authenticates the request, let it insert its result as a request extension and register `bus_from_extension::<T>()` on the ingress: the value is then on the Bus before the Axon runs. `ranvier_http::guard::AuthGuard` does the same for a bearer token, an API key, a cookie or a function of your own.

## Secret Management Checklist

- **Never hardcode secrets** in source code. Use environment variables:
  ```bash
  JWT_SECRET=your-256-bit-secret cargo run
  ```
- Rotate secrets periodically (at least every 90 days for production).
- Use a secret manager (HashiCorp Vault, AWS Secrets Manager, etc.) in production.
- Set minimum key length: HS256 requires at least 256 bits (32 bytes).

## CORS Configuration

Ranvier does not enforce CORS at the framework level — this is the responsibility of the HTTP adapter layer.

For `HttpIngress`-based applications, add the CORS layer of `tower-http`:

<!-- docs-snippet
fn _example(ingress: ranvier_http::HttpIngress<()>) {
@@block@@
}
-->

```rust
use http::{HeaderValue, Method};
use tower_http::cors::CorsLayer;

let ingress = ingress.layer(
    CorsLayer::new()
        .allow_origin(HeaderValue::from_static("https://your-domain.com"))
        .allow_methods([Method::GET, Method::POST]),
);
```

For studio-server, set `RANVIER_CORS_ORIGINS` to a comma-separated list of allowed origins.

## Security Headers

For production HTTP responses, set these headers (example for Cloudflare Pages `_headers` file):

```
/*
  Strict-Transport-Security: max-age=31536000; includeSubDomains; preload
  X-Content-Type-Options: nosniff
  X-Frame-Options: DENY
  Referrer-Policy: strict-origin-when-cross-origin
  Permissions-Policy: camera=(), microphone=(), geolocation=()
```

## Sensitive Data Handling

Ranvier does not classify or encrypt your data. With a persistence store, the
input and the result of every step are written to the journal as plain JSON.

- Keep secrets out of step inputs and results. Pass an identifier, and load the
  secret inside the step that needs it (from `Resources` or a secret manager).
- Protect the journal tables like the business data they hold: access rights,
  encryption at rest, and a retention period.
- Do not pass a type whose serialized form hides the value, such as one that
  serializes to `"[REDACTED]"`, between steps. A resumed workflow reads its
  input back from the journal, so the step would receive the placeholder.
  `Sensitive<T>` of `ranvier-compliance` (removed in 0.58) behaves this way in
  builds without debug assertions.

## PostgresAuditSink Configuration

Table names are validated against `[a-zA-Z_][a-zA-Z0-9_]{0,62}` at configuration time to prevent SQL injection:

<!-- docs-snippet
use ranvier_audit::postgres::PostgresAuditConfig;
fn _example(database_url: &str) -> Result<(), ranvier_audit::AuditError> {
@@block@@
Ok(())
}
-->

```rust
let config = PostgresAuditConfig::new(database_url)
    .table_name("audit_events")?;  // Returns Result — invalid names are rejected
```

## Bus Access Policies

Use `BusAccessPolicy` to restrict which resources a Transition can access:

<!-- docs-snippet
use ranvier_core::prelude::*;
use ranvier_audit::{AuditLogger, InMemoryAuditSink};
struct PaymentGateway;
fn _example(bus: &mut Bus) {
@@block@@
}
-->

```rust
bus.set_access_policy("PaymentTransition", Some(
    BusAccessPolicy::allow_only(vec![
        BusTypeRef::of::<PaymentGateway>(),
        BusTypeRef::of::<AuditLogger<InMemoryAuditSink>>(),
    ])
));
```

Policy violations are logged via `tracing::error!` and return `None` (no panic).

For explicit error handling, use `bus.get::<T>()` which returns `Result<&T, BusAccessError>`.

## Error Response Configuration

In release builds, `outcome_to_response()` returns a generic `"Internal server error"` message without exposing internal details. In debug builds, the full error is included for development convenience.

For custom error formatting, use `outcome_to_response_with_error()` or implement `IntoProblemDetail` for RFC 7807 responses.

## OWASP Top 10 Mapping

| # | OWASP Category | Ranvier Coverage |
|---|---|---|
| A01 | Broken Access Control | `BusAccessPolicy`, `AuthContext`, `IamVerifier` |
| A02 | Cryptographic Failures | Constant-time token comparison; encryption of stored and sent data is the application's responsibility |
| A03 | Injection | `PostgresAuditSink` table name validation, parameterized queries |
| A04 | Insecure Design | Schematic-first architecture, explicit Outcome types |
| A05 | Security Misconfiguration | Production error masking, configurable CORS |
| A06 | Vulnerable Components | Regular dependency audits recommended |
| A07 | Auth Failures | `IamVerifier` trait, JWT validation patterns in examples |
| A08 | Data Integrity Failures | `AuditChain` tamper-proof hash chain |
| A09 | Logging & Monitoring | `Inspector`, `AuditLogger`, `tracing` integration |
| A10 | SSRF | No HTTP client in core — application responsibility |

## Reporting Vulnerabilities

If you discover a security vulnerability in Ranvier:

1. **Do not** open a public GitHub issue.
2. Email **contact@cellaxon.com** with:
   - Description of the vulnerability
   - Steps to reproduce
   - Affected versions
3. We will acknowledge receipt within 48 hours.
4. Which versions get fixes, and how fast, is in the [Security Policy](docs/SECURITY.md). The known defects of 0.59.x are not fixed until 0.60 is out: its [Known Issues](docs/KNOWN_ISSUES.md) say how to protect an application.
