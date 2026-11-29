// Generated from ranvier/docs/guides/auth-comparison.ko.md by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/guides/auth-comparison.ko.md:75
#[rustfmt::skip]
mod b01 {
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
async fn protected_handler(req: Request, bus: &mut Bus) -> Outcome<String, AppError> { todo!(); }
fn _example() {
#[transition]
async fn authenticate(req: Request, res: &(), bus: &mut Bus) -> Outcome<Request, AppError> {
    let secret = std::env::var("JWT_SECRET").unwrap_or_default();
    let Some(token) = extract_token(&req) else {
        return Outcome::Fault(AppError::Unauthorized);
    };
    let auth_ctx = match validate_jwt(token, &secret) {
        Ok(auth_ctx) => auth_ctx,
        Err(e) => return Outcome::Fault(e),
    };
    bus.insert_shared(auth_ctx); // Store in Bus (shared with parallel branches)
    Outcome::Next(req)
}

#[transition]
async fn authorize(req: Request, res: &(), bus: &mut Bus) -> Outcome<Request, AppError> {
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::Fault(AppError::Unauthorized);
    };
    if !auth.roles.contains(&"admin".into()) {
        return Outcome::Fault(AppError::Unauthorized);
    }
    Outcome::Next(req)
}

let pipeline = Axon::typed::<Request, AppError>("auth-pipeline")
    .then(authenticate)
    .then(authorize)
    .then(protected_handler);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:141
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
        roles: vec!["user".into()], // "admin" 누락
    });

    let result = authorize.run(Request::default(), &(), &mut bus).await;
    assert!(matches!(result, Outcome::Fault(_)));
}
}

// ranvier/docs/guides/auth-comparison.ko.md:190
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
    .then(audit_log)         // ← 감사 로깅 추가
    .then(check_subscription) // ← 구독 확인 추가
    .then(authorize)
    .then(protected_handler);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:229
#[rustfmt::skip]
mod b04 {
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
    .parallel_with_bus_policy(
        vec![Arc::new(authorize), Arc::new(check_subscription)],
        ParallelStrategy::AllMustSucceed,
        ParallelBusPolicy::InheritShared, // Both run in parallel and read the shared AuthContext
    )
    .then(protected_handler);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:285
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
        request.extensions_mut().insert(auth_ctx); // extensions에 저장
        ready(Ok(request))
    }
}

let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(AsyncRequireAuthorizationLayer::new(JwtAuthorizer { secret }))
    .service(ranvier_adapter);

#[transition]
async fn handler(_input: (), _res: &(), bus: &mut Bus) -> Outcome<String, AppError> {
    // 어댑터가 request.extensions()에서 AuthContext 추출 → Bus로
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::Fault(AppError::Unauthorized);
    };
    // 비즈니스 로직...
    Outcome::Next(format!("Hello, {}", auth.user_id))
}
}
}

// ranvier/docs/guides/auth-comparison.ko.md:361
#[rustfmt::skip]
mod b06 {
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
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))
    .layer(jwt_auth_layer(secret))
    .service(ranvier_adapter);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:422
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
// Tower-to-Ranvier 어댑터에서
let auth_ctx = req.extensions().get::<AuthContext>().cloned();
if let Some(ctx) = auth_ctx {
    bus.insert(ctx);
}
}
}

// ranvier/docs/guides/auth-comparison.ko.md:498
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
// Tower가 범용 HTTP 관심사 처리
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())          // Tower: CORS
    .layer(TraceLayer::new_for_http())       // Tower: 추적
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30))) // Tower: Timeout
    .service(ranvier_adapter);

// Ranvier가 비즈니스 로직 처리 (인증 포함)
let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)  // Ranvier: JWT 검증
    .then(authorize)     // Ranvier: 역할 확인
    .then(handler);      // Ranvier: 비즈니스 로직
}
}

// ranvier/docs/guides/auth-comparison.ko.md:554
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
    .layer(jwt_auth_layer(secret))  // Tower: 인증 (유지)
    .service(ranvier_adapter);      // Ranvier: 비즈니스 로직만
}
}

// ranvier/docs/guides/auth-comparison.ko.md:595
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
    .layer(CorsLayer::permissive()) // Tower: CORS (유지)
    .service(ranvier_adapter);      // Ranvier: 인증 + 비즈니스 로직

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)             // Ranvier: 인증 (새로)
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:632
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
// 순수 Ranvier (Tower 없음)
let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)
    .then(authorize)
    .then(handler);
let http_ingress = Ranvier::http::<()>()
    .post_json("/protected", auth_pipeline);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:683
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
// CORS/Trace를 위해 Tower 추가, 인증은 Ranvier 유지
let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .service(ranvier_adapter);

let auth_pipeline = Axon::typed::<Request, AppError>("auth")
    .then(authenticate)  // Ranvier: 인증
    .then(handler);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:728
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
    .layer(jwt_auth_layer(secret))  // Tower: 인증
    .service(ranvier_adapter);

// 어댑터가 extensions에서 AuthContext 추출 → Bus로
let auth_pipeline = Axon::typed::<Request, AppError>("business")
    .then(handler);  // Ranvier: 비즈니스 로직만
}
}

// ranvier/docs/guides/auth-comparison.ko.md:789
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
        roles: vec!["user".into()], // "admin" 누락
    });

    let result = authorize.run(Request::default(), &(), &mut bus).await;
    assert!(matches!(result, Outcome::Fault(_)));
}
}

// ranvier/docs/guides/auth-comparison.ko.md:843
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use http::{Request, StatusCode};
use tower::{ServiceBuilder, ServiceExt};
fn jwt_auth_layer(secret: &str) -> tower::layer::util::Identity {
    tower::layer::util::Identity::new()
}
#[derive(Clone)]
struct test_handler;
impl tower::Service<Request<String>> for test_handler {
    type Response = http::Response<String>;
    type Error = std::convert::Infallible;
    type Future = std::future::Ready<Result<Self::Response, Self::Error>>;
    fn poll_ready(&mut self, _cx: &mut std::task::Context<'_>) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn call(&mut self, _request: Request<String>) -> Self::Future {
        std::future::ready(Ok(http::Response::new(String::new())))
    }
}
#[tokio::test]
async fn test_auth_middleware() {
    let app = ServiceBuilder::new()
        .layer(jwt_auth_layer("test-secret"))
        .service(test_handler);

    let req = Request::builder()
        .header("Authorization", "Bearer valid-token")
        .body(String::new())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}
}

// ranvier/docs/guides/auth-comparison.ko.md:954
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
    .then(authenticate)          // JWT 검증
    .then(check_subscription)    // 프리미엄 기능 확인
    .then(authorize_buyer)       // "buyer" 역할 필요
    .then(rate_limit_user)       // 사용자별 속도 제한
    .then(process_order);        // 비즈니스 로직
}
}

// ranvier/docs/guides/auth-comparison.ko.md:1016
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
    .layer(oidc_auth_layer())       // 기존 Tower 인증
    .layer(session_layer())          // 기존 Tower 세션
    .service(ranvier_adapter);

let workflow_pipeline = Axon::typed::<Request, AppError>("workflow")
    .then(workflow_handler);  // 새로운 Ranvier 로직 (인증 없음, Tower가 처리)
}
}
