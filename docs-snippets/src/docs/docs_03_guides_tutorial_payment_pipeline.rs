// Generated from docs/03_guides/tutorial_payment_pipeline.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/tutorial_payment_pipeline.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String, // "card", "bank_transfer", "wallet"
    pub currency: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}

#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
}

// docs/03_guides/tutorial_payment_pipeline.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn validate_order(
    order: OrderRequest, _resources: &(), _bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    if order.order_id.is_empty() {
        return Outcome::Fault("order_id is required".into());
    }
    if order.amount_cents == 0 {
        return Outcome::Fault("amount must be greater than zero".into());
    }
    if order.currency.len() != 3 {
        return Outcome::Fault("currency must be a 3-letter ISO code".into());
    }
    tracing::info!(order_id = %order.order_id, "order validated");
    Outcome::Next(order)
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn detect_fraud(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    let score = if order.amount_cents > 100_000 { 80 } else { 10 };
    bus.insert(FraudScore(score));
    if score >= 90 {
        return Outcome::Fault(format!("order {} flagged (score={})", order.order_id, score));
    }
    tracing::info!(order_id = %order.order_id, score, "fraud check passed");
    Outcome::Next(order)
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn route_payment(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    let provider = match order.payment_method.as_str() {
        "card" => "stripe",
        "bank_transfer" => "plaid",
        "wallet" => "internal-ledger",
        other => return Outcome::Fault(format!("unsupported method: {}", other)),
    };
    bus.insert(RoutedProvider(provider.to_string()));
    tracing::info!(order_id = %order.order_id, provider, "payment routed");
    Outcome::Next(order)
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn settle_payment(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<PaymentResult, String> {
    let provider = bus.get_cloned::<RoutedProvider>()
        .map(|p| p.0).unwrap_or_else(|_| "unknown".into());
    let provider_ref = format!("{}-{}", provider, uuid::Uuid::new_v4());
    tracing::info!(order_id = %order.order_id, %provider_ref, "settled");
    Outcome::Next(PaymentResult {
        order_id: order.order_id, provider_ref, settled: true,
    })
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn route_payment_branching(
    order: OrderRequest, _resources: &(), _bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    match order.payment_method.as_str() {
        "card" => Outcome::Branch(
            "card-processor".into(),
            Some(serde_json::to_value(&order).unwrap()),
        ),
        "bank_transfer" => Outcome::Branch(
            "bank-processor".into(),
            Some(serde_json::to_value(&order).unwrap()),
        ),
        other => Outcome::Fault(format!("unsupported method: {}", other)),
    }
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[derive(Clone, Debug)]
struct AuthorizationId(String);
#[derive(Clone, Debug)]
struct CaptureId(String);

#[transition]
async fn authorize_payment(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    let auth_id = format!("auth-{}", order.order_id);
    bus.insert(AuthorizationId(auth_id.clone()));
    tracing::info!(order_id = %order.order_id, %auth_id, "authorized");
    Outcome::Next(order)
}

#[transition]
async fn reverse_authorization(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<(), String> {
    let auth_id = bus.get_cloned::<AuthorizationId>()
        .map(|a| a.0).unwrap_or_else(|_| "unknown".into());
    tracing::warn!(%auth_id, "COMPENSATION: reversed authorization");
    Outcome::Next(())
}

#[transition]
async fn capture_payment(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<OrderRequest, String> {
    let capture_id = format!("cap-{}", order.order_id);
    bus.insert(CaptureId(capture_id.clone()));
    tracing::info!(order_id = %order.order_id, %capture_id, "captured");
    Outcome::Next(order)
}

#[transition]
async fn refund_capture(
    order: OrderRequest, _resources: &(), bus: &mut Bus,
) -> Outcome<(), String> {
    let capture_id = bus.get_cloned::<CaptureId>()
        .map(|c| c.0).unwrap_or_else(|_| "unknown".into());
    tracing::warn!(%capture_id, "COMPENSATION: refunded capture");
    Outcome::Next(())
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn validate_order(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn detect_fraud(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn authorize_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn reverse_authorization(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn capture_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn refund_capture(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn settle_payment(order: OrderRequest) -> Outcome<PaymentResult, String> {
    todo!()
}
fn build_payment_saga() -> Axon<OrderRequest, PaymentResult, String> {
    Axon::typed::<OrderRequest, String>("payment-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(validate_order)
        .then(detect_fraud)
        .then_compensated(authorize_payment, reverse_authorization)
        .then_compensated(capture_payment, refund_capture)
        .then(settle_payment)
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn validate_order(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn detect_fraud(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn authorize_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn reverse_authorization(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn capture_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn refund_capture(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn settle_payment(order: OrderRequest) -> Outcome<PaymentResult, String> {
    todo!()
}
fn build_payment_saga() -> Axon<OrderRequest, PaymentResult, String> {
    Axon::typed::<OrderRequest, String>("payment-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(validate_order)
        .then(detect_fraud)
        .then_compensated(authorize_payment, reverse_authorization)
        .then_compensated(capture_payment, refund_capture)
        .then(settle_payment)
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt::init();
    // Inspector on :9090 (development mode; see RANVIER_MODE)
    let saga = build_payment_saga().serve_inspector(9090);

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .post_typed_json_out("/api/payment", saga)
        .run(())
        .await?;
    Ok(())
}
}

// docs/03_guides/tutorial_payment_pipeline.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OrderRequest {
    pub order_id: String,
    pub customer_id: String,
    pub amount_cents: u64,
    pub payment_method: String,
    pub currency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaymentResult {
    pub order_id: String,
    pub provider_ref: String,
    pub settled: bool,
}
#[derive(Clone, Debug)]
struct FraudScore(u32);
#[derive(Clone, Debug)]
struct RoutedProvider(String);
#[transition]
async fn validate_order(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn detect_fraud(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn authorize_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn reverse_authorization(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn capture_payment(order: OrderRequest) -> Outcome<OrderRequest, String> {
    todo!()
}
#[transition]
async fn refund_capture(order: OrderRequest) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn settle_payment(order: OrderRequest) -> Outcome<PaymentResult, String> {
    todo!()
}
fn build_payment_saga() -> Axon<OrderRequest, PaymentResult, String> {
    Axon::typed::<OrderRequest, String>("payment-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(validate_order)
        .then(detect_fraud)
        .then_compensated(authorize_payment, reverse_authorization)
        .then_compensated(capture_payment, refund_capture)
        .then(settle_payment)
}
#[cfg(test)]
mod tests {
    use super::*;
    use ranvier::prelude::*;

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn test_successful_payment() {
        let saga = build_payment_saga();
        let mut bus = Bus::new();
        let order = OrderRequest {
            order_id: "ORD-TEST-001".into(), customer_id: "C-1".into(),
            amount_cents: 5000, payment_method: "card".into(), currency: "USD".into(),
        };
        let ExecutionReport::Unpersisted { result, .. } = saga.execute(order, &(), &mut bus).await else {
            panic!("no persistence store is configured");
        };
        assert!(matches!(result, Outcome::Next(_)));
        if let Outcome::Next(ref payment) = result {
            assert_eq!(payment.order_id, "ORD-TEST-001");
            assert!(payment.settled);
        }
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn test_validation_rejects_zero_amount() {
        let saga = build_payment_saga();
        let mut bus = Bus::new();
        let order = OrderRequest {
            order_id: "ORD-BAD".into(), customer_id: "C-1".into(),
            amount_cents: 0, payment_method: "card".into(), currency: "USD".into(),
        };
        let ExecutionReport::Unpersisted { result, .. } = saga.execute(order, &(), &mut bus).await else {
            panic!("no persistence store is configured");
        };
        assert!(matches!(result, Outcome::Fault(_)));
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn test_compensation_on_failure() {
        let saga = Axon::typed::<OrderRequest, String>("compensation-test")
            .with_saga_policy(SagaPolicy::Enabled)
            .then(validate_order)
            .then_compensated(authorize_payment, reverse_authorization)
            .then_compensated(capture_payment, refund_capture)
            .then(always_fault);
        let mut bus = Bus::new();
        let order = OrderRequest {
            order_id: "ORD-COMP".into(), customer_id: "C-1".into(),
            amount_cents: 5000, payment_method: "card".into(), currency: "USD".into(),
        };
        let ExecutionReport::Unpersisted { result, .. } = saga.execute(order, &(), &mut bus).await else {
            panic!("no persistence store is configured");
        };
        assert!(matches!(result, Outcome::Fault(_)));
        // Compensations (refund_capture, reverse_authorization) ran in LIFO order
    }

    #[transition]
    async fn always_fault(
        _order: OrderRequest, _resources: &(), _bus: &mut Bus,
    ) -> Outcome<PaymentResult, String> {
        Outcome::Fault("simulated settlement failure".into())
    }
}
}
