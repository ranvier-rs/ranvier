// Generated from docs/03_guides/integration_axum_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/integration_axum_ko.md block 01: same code as docs/03_guides/integration_axum.md block 01

// docs/03_guides/integration_axum_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use axum::{http::StatusCode, response::IntoResponse, Json};
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct OrderRequest;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order;
#[transition]
async fn validate_order(input: OrderRequest) -> Outcome<Order, String> {
    todo!()
}
#[transition]
async fn reserve_inventory(order: Order) -> Outcome<Order, String> {
    todo!()
}
#[transition]
async fn release_inventory(order: Order) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn charge_payment(order: Order) -> Outcome<Order, String> {
    todo!()
}
#[transition]
async fn refund_payment(order: Order) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn confirm_shipping(order: Order) -> Outcome<Order, String> {
    todo!()
}
#[transition]
async fn cancel_shipment(order: Order) -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn complete_order(order: Order) -> Outcome<Order, String> {
    todo!()
}
use ranvier_core::saga::SagaPolicy;

async fn process_order_saga(
    Json(request): Json<OrderRequest>,
) -> impl IntoResponse {
    let saga = Axon::typed::<OrderRequest, String>("order-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(validate_order)
        .then_compensated(reserve_inventory, release_inventory)
        .then_compensated(charge_payment, refund_payment)
        .then_compensated(confirm_shipping, cancel_shipment)
        .then(complete_order);

    let mut bus = Bus::new();
    match saga.execute(request, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => (StatusCode::OK, Json(result)).into_response(),
        ExecutionReport::Unpersisted { result: Outcome::Fault(err), .. } => {
            // 보상이 이미 실행됨 — 재고 해제, 결제 환불 완료
            (StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({
                "error": err,
                "compensated": true
            }))).into_response()
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
}

// docs/03_guides/integration_axum_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use axum::{http::StatusCode, response::IntoResponse, Json};
use ranvier::prelude::*;
struct DatabasePool;
impl DatabasePool {
    async fn insert_user(&self, user: &ValidatedUser) -> Result<User, String> { todo!() }
}
#[derive(serde::Serialize, serde::Deserialize)]
struct CreateUserRequest;
#[derive(serde::Serialize, serde::Deserialize)]
struct ValidatedUser;
#[derive(serde::Serialize, serde::Deserialize)]
struct User;
#[transition]
async fn validate_input(input: CreateUserRequest) -> Outcome<CreateUserRequest, String> {
    todo!()
}
#[transition]
async fn check_duplicates(input: CreateUserRequest) -> Outcome<ValidatedUser, String> {
    todo!()
}
use axum::extract::State;
use std::sync::Arc;

struct AppState {
    db: Arc<DatabasePool>,
}

async fn create_user_handler(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateUserRequest>,
) -> impl IntoResponse {
    let pipeline = Axon::typed::<CreateUserRequest, String>("create-user")
        .then(validate_input)
        .then(check_duplicates)
        .then(insert_user);

    let mut bus = Bus::new();
    bus.insert(state.db.clone()); // Axum state → Ranvier Bus

    match pipeline.execute(request, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(user), .. } => (StatusCode::CREATED, Json(user)).into_response(),
        ExecutionReport::Unpersisted { result: Outcome::Fault(err), .. } => {
            (StatusCode::BAD_REQUEST, Json(serde_json::json!({"error": err}))).into_response()
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// Transition 내부에서 Bus로부터 읽기:
#[transition]
async fn insert_user(input: ValidatedUser, bus: &mut Bus) -> Outcome<User, String> {
    let db = bus.get_cloned::<Arc<DatabasePool>>().unwrap();
    let user = try_outcome!(db.insert_user(&input).await);
    Outcome::Next(user)
}
}
