// Generated from ranvier/std/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/std/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[ranvier_macros::transition]
async fn business_logic(input: Request) -> ranvier_core::Outcome<String, String> {
    let _ = ();
    todo!()
}
fn _example(cors_config: ranvier_guard::CorsConfig) {
use ranvier_guard::prelude::*;
use ranvier_runtime::Axon;

let pipeline = Axon::<Request, Request, String>::new("Guarded API")
    .then(CorsGuard::new(cors_config))
    .then(RateLimitGuard::new(100, 60_000))  // 100 req/min
    .then(IpFilterGuard::allow_list(["127.0.0.1"]))
    .then(business_logic);
}
}
