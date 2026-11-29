// Generated from ranvier/SECURITY.md by scripts/docs-snippets.mjs. Do not edit.

// ranvier/SECURITY.md:37
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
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

// ranvier/SECURITY.md:95
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
fn _example(ingress: ranvier_http::HttpIngress<()>) {
use ranvier_guard::prelude::*;

let ingress = ingress.guard(CorsGuard::<()>::new(CorsConfig {
    allowed_origins: vec!["https://your-domain.com".into()],
    allowed_methods: vec!["GET".into(), "POST".into(), "OPTIONS".into()],
    ..CorsConfig::default()
}));
}
}

// ranvier/SECURITY.md:130
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
fn _example() {
use ranvier_compliance::{Sensitive, ClassificationLevel};

let email = Sensitive::new("user@example.com".to_string());
// Debug output: [REDACTED:Restricted]
// Display output: [REDACTED]
// Release build serialization: "[REDACTED]"
// Debug build serialization: "user@example.com" (for development)
}
}

// ranvier/SECURITY.md:154
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier_audit::postgres::PostgresAuditConfig;
fn _example(database_url: &str) -> Result<(), ranvier_audit::AuditError> {
let config = PostgresAuditConfig::new(database_url)
    .table_name("audit_events")?;  // Returns Result — invalid names are rejected
Ok(())
}
}

// ranvier/SECURITY.md:172
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier_core::prelude::*;
struct PaymentGateway;
struct AuditLogger;
fn _example(bus: &mut Bus) {
bus.set_access_policy("PaymentTransition", Some(
    BusAccessPolicy::allow_only(vec![
        BusTypeRef::of::<PaymentGateway>(),
        BusTypeRef::of::<AuditLogger>(),
    ])
));
}
}
