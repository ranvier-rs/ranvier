// Generated from docs/03_guides/security_hardening_guide.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/security_hardening_guide.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct DatabasePool;
impl DatabasePool { fn list_orders(&self) -> Vec<Order> { todo!() } }
struct Order;
struct UserSecrets;
use ranvier::prelude::*;

// bus_allow restricts which Bus types this Transition can access.
// Any other type is rejected at runtime: get() returns BusAccessError::Unauthorized.
#[transition(bus_allow = [DatabasePool])]
async fn load_orders(_input: (), bus: &mut Bus) -> Outcome<Vec<Order>, String> {
    let pool = match bus.get::<DatabasePool>() {
        Ok(pool) => pool,
        Err(error) => return Outcome::Fault(error.to_string()),
    };
    // UserSecrets is NOT in bus_allow — bus.get::<UserSecrets>() is Unauthorized
    Outcome::Next(pool.list_orders())
}
}

// docs/03_guides/security_hardening_guide.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build(ingress: ranvier_http::HttpIngress<()>) {
use http::{HeaderName, HeaderValue, header};
use tower_http::set_header::SetResponseHeaderLayer;

let csp = "default-src 'self'; img-src 'self' data: https:; \
    connect-src 'self' https://api.example.com; frame-ancestors 'none'";
let headers: [(HeaderName, &'static str); 5] = [
    (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000; includeSubDomains"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (header::CONTENT_SECURITY_POLICY, csp),
];
let ingress = headers.into_iter().fold(ingress, |ingress, (name, value)| {
    ingress.layer(SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value)))
});
let _ = ingress;
}
}

// docs/03_guides/security_hardening_guide.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build(ingress: ranvier_http::HttpIngress<()>) {
use tower::limit::GlobalConcurrencyLimitLayer;
use tower_http::limit::RequestBodyLimitLayer;

let ingress = ingress
    // At most 50 requests in progress
    .layer(GlobalConcurrencyLimitLayer::new(50))
    // Bodies over 2 MiB get 413
    .layer(RequestBodyLimitLayer::new(2 * 1024 * 1024));
let _ = ingress;
}
}
