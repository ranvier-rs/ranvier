// Generated from ranvier/docs/KNOWN_ISSUES.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/KNOWN_ISSUES.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use tower_http::cors::CorsLayer;
fn refuse_forged_requests(_: &mut http::Request<ranvier_http::Body>) -> Result<(), http::Response<ranvier_http::Body>> { Ok(()) }
fn _example(ingress: HttpIngress<()>, cors: CorsLayer) {
use tower_http::validate_request::ValidateRequestHeaderLayer;

let ingress = ingress
    .layer(ValidateRequestHeaderLayer::custom(refuse_forged_requests))
    .layer(cors); // if you have one: the layer added last sees the request first
}
}

// ranvier/docs/KNOWN_ISSUES.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
struct Charge;
struct Receipt;
async fn charge_card(_: &Charge) -> Result<Receipt, String> { Ok(Receipt) }
async fn _example(order: Charge) -> Outcome<Receipt, String> {
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

match AssertUnwindSafe(charge_card(&order)).catch_unwind().await {
    Ok(Ok(receipt)) => Outcome::next(receipt),
    Ok(Err(refused)) => Outcome::fault(refused),
    Err(_panic) => Outcome::effect_unknown(),
}
}
}
