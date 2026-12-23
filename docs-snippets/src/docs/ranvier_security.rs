// Generated from ranvier/SECURITY.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/SECURITY.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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
}

// ranvier/SECURITY.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example(ingress: ranvier_http::HttpIngress<()>) {
use http::{HeaderValue, Method};
use tower_http::cors::CorsLayer;

let ingress = ingress.layer(
    CorsLayer::new()
        .allow_origin(HeaderValue::from_static("https://your-domain.com"))
        .allow_methods([Method::GET, Method::POST]),
);
}
}

// ranvier/SECURITY.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
use ranvier_compliance::{Sensitive, ClassificationLevel};

let email = Sensitive::new("user@example.com".to_string());
// Debug output: [REDACTED:Restricted]
// Display output: [REDACTED]
// Release build serialization: "[REDACTED]"
// Debug build serialization: "user@example.com" (for development)
}
}

// ranvier/SECURITY.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_audit::postgres::PostgresAuditConfig;
fn _example(database_url: &str) -> Result<(), ranvier_audit::AuditError> {
let config = PostgresAuditConfig::new(database_url)
    .table_name("audit_events")?;  // Returns Result — invalid names are rejected
Ok(())
}
}

// ranvier/SECURITY.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_audit::{AuditLogger, InMemoryAuditSink};
struct PaymentGateway;
fn _example(bus: &mut Bus) {
bus.set_access_policy("PaymentTransition", Some(
    BusAccessPolicy::allow_only(vec![
        BusTypeRef::of::<PaymentGateway>(),
        BusTypeRef::of::<AuditLogger<InMemoryAuditSink>>(),
    ])
));
}
}
