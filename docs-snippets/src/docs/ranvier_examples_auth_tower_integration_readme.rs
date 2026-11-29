// Generated from ranvier/examples/auth-tower-integration/README.md by scripts/docs-snippets.mjs. Do not edit.

// ranvier/examples/auth-tower-integration/README.md:56
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer, timeout::TimeoutLayer};

let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(jwt_auth_layer(secret))  // Your custom auth layer
    .service(ranvier_adapter);
}
}

// ranvier/examples/auth-tower-integration/README.md:102
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
#[derive(Clone)]
struct existing_tower_app;
fn _example(cors_layer: tower_http::cors::CorsLayer, jwt_auth_layer: tower::layer::util::Identity) {
let service = ServiceBuilder::new()
    .layer(cors_layer)
    .layer(jwt_auth_layer)
    .service(existing_tower_app);  // Still pure Tower
}
}

// ranvier/examples/auth-tower-integration/README.md:121
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
#[derive(Clone)]
struct existing_tower_app;
fn _example(cors_layer: tower_http::cors::CorsLayer, jwt_auth_layer: tower::layer::util::Identity) {
let service = ServiceBuilder::new()
    .layer(cors_layer)
    .layer(jwt_auth_layer)
    .service(ranvier_adapter);  // New endpoints use Ranvier
}
}

// ranvier/examples/auth-tower-integration/README.md:392: same code as ranvier/examples/auth-tower-integration/README.ko.md:397

// ranvier/examples/auth-tower-integration/README.md:416: same code as ranvier/examples/auth-tower-integration/README.ko.md:421

// ranvier/examples/auth-tower-integration/README.md:439: same code as ranvier/examples/auth-tower-integration/README.ko.md:444

// ranvier/examples/auth-tower-integration/README.md:464: same code as ranvier/examples/auth-tower-integration/README.ko.md:469
