// Generated from ranvier/examples/auth-tower-integration/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/examples/auth-tower-integration/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(jwt_auth_layer(secret))  // Your custom auth layer
    .service(ranvier_adapter);
}
}

// ranvier/examples/auth-tower-integration/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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

// ranvier/examples/auth-tower-integration/README.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
#[derive(Clone)]
struct existing_tower_app;
fn _example(cors_layer: tower_http::cors::CorsLayer, jwt_auth_layer: tower::layer::util::Identity) {
// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(cors_layer)
    .layer(jwt_auth_layer)
    .service(ranvier_adapter);  // New endpoints use Ranvier
}
}

// ranvier/examples/auth-tower-integration/README.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
use tower_http::cors::CorsLayer;

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}

// ranvier/examples/auth-tower-integration/README.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
use tower_http::trace::TraceLayer;

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(TraceLayer::new_for_http())
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}

// ranvier/examples/auth-tower-integration/README.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
use tower::limit::RateLimitLayer;
use std::time::Duration;

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}

// ranvier/examples/auth-tower-integration/README.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: String) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: String) {
use tower_http::timeout::TimeoutLayer;

// ranvier_adapter: the Axon adapter service in src/adapter.rs (AxonService)
let service = ServiceBuilder::new()
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}
