// Generated from docs/03_guides/security_hardening_guide_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/security_hardening_guide_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct DatabasePool;
impl DatabasePool { fn list_orders(&self) -> Vec<Order> { todo!() } }
struct Order;
struct UserSecrets;
use ranvier::prelude::*;

// bus_allow는 이 Transition이 접근할 수 있는 Bus 타입을 제한합니다.
// 그 밖의 타입은 런타임에 거부됩니다: get()이 BusAccessError::Unauthorized를 반환합니다.
#[transition(bus_allow = [DatabasePool])]
async fn load_orders(_input: (), bus: &mut Bus) -> Outcome<Vec<Order>, String> {
    let pool = match bus.get::<DatabasePool>() {
        Ok(pool) => pool,
        Err(error) => return Outcome::Fault(error.to_string()),
    };
    // UserSecrets는 bus_allow에 없음 — bus.get::<UserSecrets>()는 Unauthorized
    Outcome::Next(pool.list_orders())
}
}

// docs/03_guides/security_hardening_guide_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build() {
use ranvier_guard::prelude::*;

let security = SecurityHeadersGuard::<()>::new(
    SecurityPolicy::new().with_csp("default-src 'self'"),
);
// 포함: HSTS, X-Frame-Options: DENY, X-Content-Type-Options: nosniff,
// X-XSS-Protection, Referrer-Policy, 위 CSP
}
}

// docs/03_guides/security_hardening_guide_ko.md block 03: same code as docs/03_guides/security_hardening_guide.md block 03

// docs/03_guides/security_hardening_guide_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build() {
use ranvier_guard::prelude::*;

// 속도 제한: 클라이언트(Bus의 ClientIdentity)당 분당 100개 요청
let rate_limit = RateLimitGuard::<()>::new(100, 60_000);

// 동시성 제한: 최대 50개 동시 요청 (엣지의 Tower 레이어)
let conn_limit = tower::limit::ConcurrencyLimitLayer::new(50);

// 요청 크기 제한: 2MB 초과 본문 거부 (Content-Length)
let size_limit = RequestSizeLimitGuard::<()>::max_2mb();
}
}
