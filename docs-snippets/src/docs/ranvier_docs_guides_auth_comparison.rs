// Generated from ranvier/docs/guides/auth-comparison.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/guides/auth-comparison.md block 01: same code as ranvier/docs/guides/auth-comparison.ko.md block 01

// ranvier/docs/guides/auth-comparison.md block 02: same code as ranvier/docs/guides/auth-comparison.ko.md block 02

// ranvier/docs/guides/auth-comparison.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn audit_log(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn check_subscription(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn protected_handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
let pipeline = Axon::typed::<Request, AppError>("auth-pipeline")
    .then(authenticate)
    .then(audit_log)         // ← Add audit logging
    .then(check_subscription) // ← Add subscription check
    .then(authorize)
    .then(protected_handler);
}
}

// ranvier/docs/guides/auth-comparison.md block 04: same code as ranvier/docs/guides/auth-comparison.ko.md block 04

// ranvier/docs/guides/auth-comparison.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
#[derive(Clone)]
struct ranvier_adapter;
fn bearer_token<B>(request: &http::Request<B>) -> Option<&str> {
    todo!()
}
fn _example(secret: String) {
use std::future::{ready, Ready};
use http::{Request, Response, StatusCode};
use tower::ServiceBuilder;
use tower_http::auth::{AsyncAuthorizeRequest, AsyncRequireAuthorizationLayer};
use tower_http::cors::CorsLayer;

#[derive(Clone)]
struct JwtAuthorizer { secret: String }

impl<B> AsyncAuthorizeRequest<B> for JwtAuthorizer {
    type RequestBody = B;
    type ResponseBody = String;
    type Future = Ready<Result<Request<B>, Response<String>>>;

    fn authorize(&mut self, mut request: Request<B>) -> Self::Future {
        let auth_ctx = bearer_token(&request).and_then(|token| validate_jwt(token, &self.secret).ok());
        let Some(auth_ctx) = auth_ctx else {
            let mut unauthorized = Response::new("Unauthorized".to_string());
            *unauthorized.status_mut() = StatusCode::UNAUTHORIZED;
            return ready(Err(unauthorized));
        };
        request.extensions_mut().insert(auth_ctx); // Store in extensions
        ready(Ok(request))
    }
}

// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(AsyncRequireAuthorizationLayer::new(JwtAuthorizer { secret }))
    .service(ranvier_adapter);

#[transition]
async fn handler(_input: (), _res: &(), bus: &mut Bus) -> Outcome<String, AppError> {
    // Adapter must extract AuthContext from request.extensions() → Bus
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::Fault(AppError::Unauthorized);
    };
    // Business logic...
    Outcome::Next(format!("Hello, {}", auth.subject))
}
}
}

// ranvier/docs/guides/auth-comparison.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: &str) {
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
// jwt_auth_layer(secret): your Tower JWT layer (one is in examples/auth-tower-integration)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}

// ranvier/docs/guides/auth-comparison.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
fn _example(req: http::Request<String>, bus: &mut Bus) {
// In Tower-to-Ranvier adapter
let auth_ctx = req.extensions().get::<AuthContext>().cloned();
if let Some(ctx) = auth_ctx {
    bus.insert(ctx);
}
}
}

// ranvier/docs/guides/auth-comparison.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
// Tower handles cross-cutting HTTP concerns
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())          // Tower: CORS
    .layer(TraceLayer::new_for_http())       // Tower: Tracing
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30))) // Tower: Timeout
    .service(ranvier_adapter);

// Ranvier handles business logic (including auth)
let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)  // Ranvier: JWT validation
    .then(authorize)     // Ranvier: Role check
    .then(handler);      // Ranvier: Business logic
}
}

// ranvier/docs/guides/auth-comparison.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn _example(secret: &str) {
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
// jwt_auth_layer(secret): your Tower JWT layer (one is in examples/auth-tower-integration)
let service = ServiceBuilder::new()
    .layer(jwt_auth_layer(secret))  // Tower: Auth (keep)
    .service(ranvier_adapter);      // Ranvier: Business logic only
}
}

// ranvier/docs/guides/auth-comparison.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive()) // Tower: CORS (keep)
    .service(ranvier_adapter);      // Ranvier: Auth + business logic

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)             // Ranvier: Auth (new)
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
// Pure Ranvier (no Tower)
let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)
    .then(authorize)
    .then(handler);
let http_ingress = Ranvier::http::<()>()
    .post_json("/protected", auth_pipeline);
}
}

// ranvier/docs/guides/auth-comparison.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
// Add Tower for CORS/Trace, keep Ranvier for auth
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .service(ranvier_adapter);

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)  // Ranvier: Auth
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example(secret: &str) {
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
// jwt_auth_layer(secret): your Tower JWT layer (one is in examples/auth-tower-integration)
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(jwt_auth_layer(secret))  // Tower: Auth
    .service(ranvier_adapter);

// Adapter extracts AuthContext from extensions → Bus
let auth_pipeline = Axon::typed::<Request, AppError>("business")
    .then(handler);  // Ranvier: Business logic only
}
}

// ranvier/docs/guides/auth-comparison.md block 14: same code as ranvier/docs/guides/auth-comparison.ko.md block 14

// ranvier/docs/guides/auth-comparison.md block 15: same code as ranvier/docs/guides/auth-comparison.ko.md block 15

// ranvier/docs/guides/auth-comparison.md block 16
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn check_subscription(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn authorize_buyer(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn rate_limit_user(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[transition]
async fn process_order(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
let checkout_pipeline = Axon::typed::<Request, AppError>("checkout")
    .then(authenticate)          // JWT validation
    .then(check_subscription)    // Premium features check
    .then(authorize_buyer)       // Must have "buyer" role
    .then(rate_limit_user)       // Per-user rate limit
    .then(process_order);        // Business logic
}
}

// ranvier/docs/guides/auth-comparison.md block 17
#[rustfmt::skip]
mod b17 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized, InvalidToken }
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String> }
fn extract_token(req: &Request) -> Option<&str> {
    req.authorization.as_deref()?.strip_prefix("Bearer ")
}
fn validate_jwt(token: &str, secret: &str) -> Result<AuthContext, AppError> {
    todo!()
}
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower::limit::RateLimitLayer;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
#[derive(Clone)]
struct ranvier_adapter;
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn oidc_auth_layer() -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
fn session_layer() -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[transition]
async fn workflow_handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
// ranvier_adapter: your Tower service that runs a Ranvier Axon
// (like AxonService in examples/auth-tower-integration/src/adapter.rs)
// oidc_auth_layer(), session_layer(): your existing Tower layers
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(oidc_auth_layer())       // Existing Tower auth
    .layer(session_layer())          // Existing Tower session
    .service(ranvier_adapter);

let workflow_pipeline = Axon::typed::<Request, AppError>("workflow")
    .then(workflow_handler);  // New Ranvier logic (no auth, Tower handles it)
}
}
