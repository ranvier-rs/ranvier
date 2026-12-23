// Generated from ranvier/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/README.md block 01: same code as docs/03_guides/quickstart.md block 01

// ranvier/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct OrderRequest { id: String }
#[ranvier_macros::transition]
async fn validate_order(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn reserve_inventory(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn release_inventory(input: OrderRequest) -> Outcome<(), String> {
    let _ = ();
    Outcome::next(())
}
#[ranvier_macros::transition]
async fn charge_payment(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn refund_payment(input: OrderRequest) -> Outcome<(), String> {
    let _ = ();
    Outcome::next(())
}
#[ranvier_macros::transition]
async fn complete_order(input: OrderRequest) -> Outcome<serde_json::Value, String> {
    let _ = ();
    Outcome::next(serde_json::json!({ "id": input.id }))
}
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

let orders = Axon::typed::<OrderRequest, String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(validate_order)
    .then_compensated(reserve_inventory, release_inventory)
    .then_compensated(charge_payment, refund_payment)
    .then(complete_order);

Ranvier::http()
    .bind("127.0.0.1:3000")
    .post_typed("/api/orders", orders)
    .run(())
    .await?;
Ok(())
}
}
