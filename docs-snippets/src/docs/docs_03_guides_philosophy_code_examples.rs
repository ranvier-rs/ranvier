// Generated from docs/03_guides/philosophy_code_examples.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/philosophy_code_examples.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { MissingHeader, InvalidToken(String), Unauthorized(String) }
fn build() {
use ranvier::prelude::*;
use jsonwebtoken::{decode, DecodingKey, Validation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Claims {
    user_id: String,
    roles: Vec<String>,
}

// Transition 1: Extract and validate JWT
#[transition]
async fn authenticate(_input: (), bus: &mut Bus) -> Outcome<Claims, AuthError> {
    // The HTTP adapter's bus_injector stores the bearer token as IamToken
    let token = match bus.get_cloned::<IamToken>() {
        Ok(IamToken(token)) => token,
        Err(_) => return Outcome::Fault(AuthError::MissingHeader),
    };

    let secret = std::env::var("JWT_SECRET").expect("JWT_SECRET not set");
    let key = DecodingKey::from_secret(secret.as_bytes());
    let claims = match decode::<Claims>(&token, &key, &Validation::default()) {
        Ok(data) => data.claims,
        Err(e) => return Outcome::Fault(AuthError::InvalidToken(e.to_string())),
    };

    Outcome::Next(claims)
}

// Transition 2: Check role-based authorization
#[transition]
async fn authorize_admin(claims: Claims) -> Outcome<Claims, AuthError> {
    if !claims.roles.iter().any(|role| role == "admin") {
        return Outcome::Fault(AuthError::Unauthorized("admin".into()));
    }
    Outcome::Next(claims)
}

// Compose pipeline
let admin_pipeline = Axon::simple::<AuthError>("admin")
    .then(authenticate)
    .then(authorize_admin)
    .then(protected_handler);
#[transition]
async fn protected_handler(claims: Claims) -> Outcome<String, AuthError> {
    todo!()
}
}
}

// docs/03_guides/philosophy_code_examples.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct OrderRequest;
struct OrderResponse;
#[derive(Debug)]
struct AppError;
fn build<S>(ranvier_handler: S) {
use http::{Request, Response, StatusCode};
use tower::ServiceBuilder;
use tower_http::auth::AsyncRequireAuthorizationLayer;

// Request body type of the wrapped service
type Body = http_body_util::Full<bytes::Bytes>;

// Tower authorization validator
async fn validate_api_key(request: Request<Body>) -> Result<Request<Body>, Response<String>> {
    let valid = request.headers()
        .get("X-API-Key")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|key| key == "secret-key-123");

    if !valid {
        let mut response = Response::new("Invalid API key".to_string());
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        return Err(response);
    }

    Ok(request)
}

// Tower handles auth (not in Schematic)
let app = ServiceBuilder::new()
    .layer(AsyncRequireAuthorizationLayer::new(validate_api_key))
    .service(ranvier_handler);

// Ranvier handles business logic (in Schematic)
#[transition]
async fn business_logic(req: OrderRequest) -> Outcome<OrderResponse, AppError> {
    // Pure business logic, no infrastructure concerns
    todo!()
}
}
}

// docs/03_guides/philosophy_code_examples.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct AppError;
#[transition]
async fn authenticate() -> Outcome<(), AppError> {
    todo!()
}
#[transition]
async fn authorize() -> Outcome<(), AppError> {
    todo!()
}
#[transition]
async fn audit_log() -> Outcome<(), AppError> {
    todo!()
}
#[transition]
async fn protected_handler() -> Outcome<String, AppError> {
    todo!()
}
fn build() {
use std::time::Duration;
use tower::{limit::RateLimitLayer, ServiceBuilder};
use tower_http::cors::CorsLayer;

// Ranvier handles business logic (visualized)
let pipeline = Axon::simple::<AppError>("protected")
    .then(authenticate)
    .then(authorize)
    .then(audit_log)
    .then(protected_handler);
let ranvier_handler = Ranvier::http()
    .post("/orders", pipeline)
    .into_raw_service(());

// Tower handles infrastructure
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())  // Infrastructure: CORS
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))  // Infrastructure: Rate limit
    .service(ranvier_handler);
}
}

// docs/03_guides/philosophy_code_examples.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(serde::Serialize, serde::Deserialize)]
struct OrderRequest;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order { discount_percent: u8 }
#[derive(serde::Serialize, serde::Deserialize)]
struct ShipmentId;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct OrderError;
fn build() {
#[transition]
async fn authenticate(req: OrderRequest, bus: &mut Bus) -> Outcome<OrderRequest, OrderError> {
    todo!()
}

#[transition]
async fn parse_order(req: OrderRequest) -> Outcome<Order, OrderError> {
    todo!()
}

#[transition]
async fn check_inventory(order: Order) -> Outcome<Order, OrderError> {
    todo!()
}

#[transition]
async fn calculate_tax(order: Order, bus: &mut Bus) -> Outcome<Order, OrderError> {
    // Tax rate depends on user's location (AuthContext in the Bus)
    todo!()
}

#[transition]
async fn apply_discount(mut order: Order, bus: &mut Bus) -> Outcome<Order, OrderError> {
    // VIP users get 10% off
    let vip = bus.get::<AuthContext>().is_ok_and(|auth| auth.has_role("vip"));
    order.discount_percent = if vip { 10 } else { 0 };
    Outcome::Next(order)
}

#[transition]
async fn charge_payment(order: Order) -> Outcome<Order, OrderError> {
    todo!()
}

#[transition]
async fn create_shipment(order: Order) -> Outcome<ShipmentId, OrderError> {
    todo!()
}

type OrderStep = Arc<dyn Transition<Order, Order, Resources = (), Error = OrderError> + Send + Sync>;

let pipeline = Axon::typed::<OrderRequest, OrderError>("order")
    .then(authenticate)
    .then(parse_order)
    .parallel(
        // Run in parallel; each branch receives a clone of the Order
        vec![
            Arc::new(check_inventory) as OrderStep,
            Arc::new(calculate_tax),
            Arc::new(apply_discount),
        ],
        ParallelStrategy::AllMustSucceed,
    )
    .then(charge_payment)
    .then(create_shipment);
}
}
