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
fn build() {
use ranvier_guard::prelude::*;

let security = SecurityHeadersGuard::<()>::new(
    SecurityPolicy::new().with_csp("default-src 'self'"),
);
// Includes: HSTS, X-Frame-Options: DENY, X-Content-Type-Options: nosniff,
// X-XSS-Protection, Referrer-Policy, and the CSP above
}
}

// docs/03_guides/security_hardening_guide.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build() {
use ranvier_guard::{SecurityHeadersGuard, SecurityPolicy};

let csp = [
    "default-src 'self'",
    "script-src 'self' https://cdn.example.com",
    "style-src 'self' 'unsafe-inline'",
    "img-src 'self' data: https:",
    "connect-src 'self' https://api.example.com",
    "frame-ancestors 'none'",
]
.join("; ");

let policy = SecurityPolicy::new().with_csp(csp);
let guard = SecurityHeadersGuard::<()>::new(policy);
}
}

// docs/03_guides/security_hardening_guide.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build() {
use ranvier_guard::prelude::*;

// Rate limiting: 100 requests per minute per client (ClientIdentity in the Bus)
let rate_limit = RateLimitGuard::<()>::new(100, 60_000);

// Concurrency limiting: max 50 in-flight requests (Tower layer at the edge)
let conn_limit = tower::limit::ConcurrencyLimitLayer::new(50);

// Request size limiting: reject bodies over 2 MB (Content-Length)
let size_limit = RequestSizeLimitGuard::<()>::max_2mb();
}
}
