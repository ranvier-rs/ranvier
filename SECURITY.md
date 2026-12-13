# Ranvier Security Guide

This document describes Ranvier's security model, recommended practices for production deployments, and how to report vulnerabilities.

## Security Model Overview

Ranvier is a **Typed Decision Engine** — it orchestrates business logic through Transitions, Outcomes, and Schematics. Security enforcement is the application developer's responsibility, but Ranvier provides building blocks to make it straightforward:

| Layer | Mechanism | Crate |
|---|---|---|
| Authentication | `IamVerifier` trait, `AuthContext` | `ranvier-core` |
| Authorization | `BusAccessPolicy`, role-based `AuthContext` | `ranvier-core` |
| Audit | `AuditSink`, `AuditChain` (tamper-proof) | `ranvier-audit` |
| Data Protection | `Sensitive<T>`, `Redact` trait, PII detection | `ranvier-compliance` |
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
- **Shared token (`with_bearer_token`, transition only).** The role is
  declared by the client and is not bound to the token: anyone holding it can
  claim any role, including `admin`, and no principal is recorded. The
  Inspector logs a warning when the shared token is accepted in production,
  and a later release will refuse it there. If you must keep it, put the
  Inspector behind a reverse proxy that authenticates each user, **removes
  any client-supplied `X-Ranvier-Role`**, sets the role for that user, and
  is the only holder of the token.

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

For applications using Tower/Hyper middleware, inject `AuthContext` into the Bus via a middleware layer that runs before the Axon is executed.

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

For `HttpIngress`-based applications, register a `CorsGuard` from `ranvier-guard`:

<!-- docs-snippet
fn _example(ingress: ranvier_http::HttpIngress<()>) {
@@block@@
}
-->

```rust
use ranvier_guard::prelude::*;

let ingress = ingress.guard(CorsGuard::<()>::new(CorsConfig {
    allowed_origins: vec!["https://your-domain.com".into()],
    allowed_methods: vec!["GET".into(), "POST".into(), "OPTIONS".into()],
    ..CorsConfig::default()
}));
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

Use `Sensitive<T>` to wrap PII/PHI data:

<!-- docs-snippet
fn _example() {
@@block@@
}
-->

```rust
use ranvier_compliance::{Sensitive, ClassificationLevel};

let email = Sensitive::new("user@example.com".to_string());
// Debug output: [REDACTED:Restricted]
// Display output: [REDACTED]
// Release build serialization: "[REDACTED]"
// Debug build serialization: "user@example.com" (for development)
```

Use `expose()` only when explicit data access is required (e.g., sending to a verified internal service over TLS).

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
| A02 | Cryptographic Failures | `Sensitive<T>` redaction, constant-time token comparison |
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
2. Email **security@cellaxon.com** with:
   - Description of the vulnerability
   - Steps to reproduce
   - Affected versions
3. We will acknowledge receipt within 48 hours.
4. We aim to release a fix within 7 days for critical vulnerabilities.
