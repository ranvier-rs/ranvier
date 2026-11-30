// Generated from docs/03_guides/cookbook_saga_compensation_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_saga_compensation_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct CreateOrderRequest;
#[derive(Clone, Serialize, Deserialize)] struct Order;
#[transition] async fn create_order(r: CreateOrderRequest) -> Outcome<Order, String> { todo!(); }
#[transition] async fn reserve_inventory(o: Order) -> Outcome<Order, String> { todo!(); }
#[transition] async fn release_inventory(o: Order) -> Outcome<(), String> { todo!(); }
#[transition] async fn authorize_payment(o: Order) -> Outcome<Order, String> { todo!(); }
#[transition] async fn refund_payment(o: Order) -> Outcome<(), String> { todo!(); }
#[transition] async fn confirm_shipping(o: Order) -> Outcome<Order, String> { todo!(); }
#[transition] async fn cancel_shipment(o: Order) -> Outcome<(), String> { todo!(); }
#[transition] async fn complete_order(o: Order) -> Outcome<String, String> { todo!(); }
fn _example() {
use ranvier_runtime::Axon;
use ranvier_core::saga::SagaPolicy;

let order_saga = Axon::typed::<CreateOrderRequest, String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(create_order)
    .then_compensated(reserve_inventory, release_inventory)
    .then_compensated(authorize_payment, refund_payment)
    .then_compensated(confirm_shipping, cancel_shipment)
    .then(complete_order);
}
}

// docs/03_guides/cookbook_saga_compensation_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct ClaimRequest;
#[derive(Clone, Serialize, Deserialize)] struct Claim;
#[transition] async fn validate_policy(r: ClaimRequest) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn assess_damage(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn void_assessment(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn approve_payout(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn revoke_approval(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn schedule_disbursement(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn cancel_disbursement(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn close_claim(c: Claim) -> Outcome<String, String> { todo!(); }
fn _example() {
let claim_saga = Axon::typed::<ClaimRequest, String>("claim-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(validate_policy)
    .then_compensated(assess_damage, void_assessment)
    .then_compensated(approve_payout, revoke_approval)
    .then_compensated(schedule_disbursement, cancel_disbursement)
    .then(close_claim);
}
}

// docs/03_guides/cookbook_saga_compensation_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct SignupRequest;
#[derive(Clone, Serialize, Deserialize)] struct Account;
#[transition] async fn create_account(r: SignupRequest) -> Outcome<Account, String> { todo!(); }
#[transition] async fn provision_resources(a: Account) -> Outcome<Account, String> { todo!(); }
#[transition] async fn deprovision_resources(a: Account) -> Outcome<(), String> { todo!(); }
#[transition] async fn send_welcome_email(a: Account) -> Outcome<Account, String> { todo!(); }
#[transition] async fn send_cancellation_email(a: Account) -> Outcome<(), String> { todo!(); }
#[transition] async fn activate_account(a: Account) -> Outcome<String, String> { todo!(); }
fn _example() {
let onboarding_saga = Axon::typed::<SignupRequest, String>("onboarding")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(create_account)
    .then_compensated(provision_resources, deprovision_resources)
    .then_compensated(send_welcome_email, send_cancellation_email)
    .then(activate_account);
}
}

// docs/03_guides/cookbook_saga_compensation_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct PaymentGateway;
impl PaymentGateway {
    async fn charge(&self, amount: f64) -> Result<String, String> { todo!() }
    async fn refund(&self, tx_id: &str) -> Result<(), String> { todo!() }
}
#[allow(non_upper_case_globals)]
static payment_gateway: PaymentGateway = PaymentGateway;
#[transition]
async fn authorize_payment(
    input: serde_json::Value,
    bus: &mut Bus,
) -> Outcome<serde_json::Value, String> {
    let result = payment_gateway.charge(input["amount"].as_f64().unwrap()).await;
    match result {
        Ok(tx_id) => {
            bus.insert(tx_id); // Store for compensation
            Outcome::Next(input)
        }
        Err(e) => Outcome::Fault(format!("Payment failed: {}", e)),
    }
}

#[transition]
async fn refund_payment(
    input: serde_json::Value,
    bus: &mut Bus,
) -> Outcome<(), String> {
    // Only refund if we have a transaction ID
    if let Ok(tx_id) = bus.get_cloned::<String>() {
        payment_gateway.refund(&tx_id).await.ok();
        tracing::warn!(tx_id = %tx_id, "Payment refunded");
    }
    Outcome::Next(())
}
}

// docs/03_guides/cookbook_saga_compensation_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Default, Serialize, Deserialize)] struct OrderRequest;
#[transition] async fn step_a(o: OrderRequest) -> Outcome<OrderRequest, String> { todo!(); }
#[transition] async fn step_b(o: OrderRequest) -> Outcome<OrderRequest, String> { todo!(); }
#[transition] async fn comp_b(o: OrderRequest) -> Outcome<(), String> { todo!(); }
#[transition] async fn step_c_fails(o: OrderRequest) -> Outcome<OrderRequest, String> { todo!(); }
#[transition] async fn comp_c(o: OrderRequest) -> Outcome<(), String> { todo!(); }
#[transition] async fn step_d(o: OrderRequest) -> Outcome<String, String> { todo!(); }
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn compensation_runs_in_reverse() {
    let saga = Axon::typed::<OrderRequest, String>("test-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(step_a)
        .then_compensated(step_b, comp_b)
        .then_compensated(step_c_fails, comp_c)
        .then(step_d);

    let mut bus = Bus::new();
    let report = saga.execute(OrderRequest::default(), &(), &mut bus).await;

    // step_c_fails returns Fault → comp_c runs, then comp_b
    assert!(matches!(
        report,
        ranvier_runtime::ExecutionReport::Unpersisted { result: Outcome::Fault(_), .. }
    ));
}
}
