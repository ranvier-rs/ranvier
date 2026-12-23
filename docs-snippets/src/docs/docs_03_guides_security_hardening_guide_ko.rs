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

// docs/03_guides/security_hardening_guide_ko.md block 02: same code as docs/03_guides/security_hardening_guide.md block 02

// docs/03_guides/security_hardening_guide_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn build(ingress: ranvier_http::HttpIngress<()>) {
use tower::limit::GlobalConcurrencyLimitLayer;
use tower_http::limit::RequestBodyLimitLayer;

let ingress = ingress
    // 동시에 처리하는 요청은 최대 50개
    .layer(GlobalConcurrencyLimitLayer::new(50))
    // 2 MiB를 넘는 본문은 413
    .layer(RequestBodyLimitLayer::new(2 * 1024 * 1024));
let _ = ingress;
}
}
