// Generated from ranvier/docs/guides/auth-comparison.md by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/guides/auth-comparison.md:75: same code as ranvier/docs/guides/auth-comparison.ko.md:75

// ranvier/docs/guides/auth-comparison.md:141
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }
#[tokio::test]
async fn test_authorize_missing_role() {
    let mut bus = Bus::new();
    bus.insert(AuthContext {
        user_id: "alice".into(),
        roles: vec!["user".into()], // Missing "admin"
    });

    let result = authorize.run(Request::default(), &(), &mut bus).await;
    assert!(matches!(result, Outcome::Fault(_)));
}
}

// ranvier/docs/guides/auth-comparison.md:190
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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

// ranvier/docs/guides/auth-comparison.md:229: same code as ranvier/docs/guides/auth-comparison.ko.md:229

// ranvier/docs/guides/auth-comparison.md:285
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
    Outcome::Next(format!("Hello, {}", auth.user_id))
}
}
}

// ranvier/docs/guides/auth-comparison.md:361: same code as ranvier/docs/guides/auth-comparison.ko.md:361

// ranvier/docs/guides/auth-comparison.md:422
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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

// ranvier/docs/guides/auth-comparison.md:498
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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

// ranvier/docs/guides/auth-comparison.md:554
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
let service = ServiceBuilder::new()
    .layer(jwt_auth_layer(secret))  // Tower: Auth (keep)
    .service(ranvier_adapter);      // Ranvier: Business logic only
}
}

// ranvier/docs/guides/auth-comparison.md:595
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive()) // Tower: CORS (keep)
    .service(ranvier_adapter);      // Ranvier: Auth + business logic

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)             // Ranvier: Auth (new)
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.md:632
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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

// ranvier/docs/guides/auth-comparison.md:683
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .service(ranvier_adapter);

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)  // Ranvier: Auth
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.md:728
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(jwt_auth_layer(secret))  // Tower: Auth
    .service(ranvier_adapter);

// Adapter extracts AuthContext from extensions → Bus
let auth_pipeline = Axon::typed::<Request, AppError>("business")
    .then(handler);  // Ranvier: Business logic only
}
}

// ranvier/docs/guides/auth-comparison.md:789
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
#[tokio::test]
async fn test_authenticate_valid_token() {
    let mut bus = Bus::new();
    let req = Request { authorization: Some("Bearer valid-token".to_string()) };

    let result = authenticate.run(req, &(), &mut bus).await;
    assert!(matches!(result, Outcome::Next(_)));

    let auth = bus.get_cloned::<AuthContext>().unwrap();
    assert_eq!(auth.user_id, "alice");
}

#[tokio::test]
async fn test_authorize_missing_role() {
    let mut bus = Bus::new();
    bus.insert(AuthContext {
        user_id: "bob".into(),
        roles: vec!["user".into()], // Missing "admin"
    });

    let result = authorize.run(Request::default(), &(), &mut bus).await;
    assert!(matches!(result, Outcome::Fault(_)));
}
}

// ranvier/docs/guides/auth-comparison.md:843: same code as ranvier/docs/guides/auth-comparison.ko.md:843

// ranvier/docs/guides/auth-comparison.md:954
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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

// ranvier/docs/guides/auth-comparison.md:1016
#[rustfmt::skip]
mod b17 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct AuthContext { user_id: String, roles: Vec<String> }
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
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(oidc_auth_layer())       // Existing Tower auth
    .layer(session_layer())          // Existing Tower session
    .service(ranvier_adapter);

let workflow_pipeline = Axon::typed::<Request, AppError>("workflow")
    .then(workflow_handler);  // New Ranvier logic (no auth, Tower handles it)
}
}
