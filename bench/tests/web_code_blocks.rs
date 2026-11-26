// Generated from public web strings by web/scripts/extract-code-blocks-fixture.mjs. Do not edit.
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_pipeline {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ValidateInput;
#[async_trait::async_trait]
impl Transition<(), String> for ValidateInput {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(String::new())
    }
}
#[derive(Clone)]
struct ProcessData;
#[async_trait::async_trait]
impl Transition<String, String> for ProcessData {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
#[derive(Clone)]
struct FormatOutput;
#[async_trait::async_trait]
impl Transition<String, String> for FormatOutput {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
fn build() {
let axon = Axon::simple::<String>("pipeline")
    .then(ValidateInput)
    .then(ProcessData)
    .then(FormatOutput);
let _ = axon;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_tenant_en {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
fn build(bus: &mut Bus) {
bus.insert(TenantId::new("tenant-a"));
// Inside transition:
let tenant = bus.read::<TenantId>();
let _ = tenant;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_tenant_ko {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
fn build(bus: &mut Bus) {
bus.insert(TenantId::new("tenant-a"));
// 트랜지션 내부에서:
let tenant = bus.read::<TenantId>();
let _ = tenant;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod dlq_policy {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
fn build(axon: Axon<String, String, String>) {
axon.with_dlq_policy(DlqPolicy::RetryThenDlq {
    max_attempts: 3,
    backoff_ms: 100,
});
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use async_trait::async_trait;
#[derive(Clone)]
struct FetchUser;
struct UserId;
struct User;
struct DbPool;
impl DbPool {
    async fn query_user(&self, _id: &UserId) -> User { User }
}
#[async_trait]
impl Transition<UserId, User> for FetchUser {
    type Error = String;
    type Resources = DbPool;

    async fn run(&self, id: UserId, pool: &DbPool, _bus: &mut Bus)
        -> Outcome<User, String> {
        Outcome::Next(pool.query_user(&id).await)
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_bus_en {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug)]
struct RequestId(String);
fn build(bus: &mut Bus) {
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// Inside transition
let tenant = bus.read::<TenantId>();
let req_id = bus.read::<RequestId>();
let _ = (tenant, req_id);
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_bus_ko {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug)]
struct RequestId(String);
fn build(bus: &mut Bus) {
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// 트랜지션 내부에서
let tenant = bus.read::<TenantId>();
let req_id = bus.read::<RequestId>();
let _ = (tenant, req_id);
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_dlq_sink {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
struct Sink;
#[async_trait::async_trait]
impl DlqSink for Sink {
    async fn store_dead_letter(&self, _: &str, _: &str, _: &str, _: &str, _: &[u8]) -> Result<(), String> { Ok(()) }
}
fn build(axon: Axon<String, String, String>, dlq_sink: Sink) {
let _ = {
axon.with_dlq_policy(DlqPolicy::RetryThenDlq {
    max_attempts: 3,
    backoff_ms: 100,
})
.with_dlq_sink(dlq_sink);
};
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_compensation_en {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::prelude::*;
use async_trait::async_trait;
struct RefundPayment;
#[async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext)
        -> anyhow::Result<()> {
        println!("Refunding trace={}", ctx.trace_id);
        Ok(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_compensation_ko {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::prelude::*;
use async_trait::async_trait;
struct RefundPayment;
#[async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext)
        -> anyhow::Result<()> {
        println!("환불 처리 trace={}", ctx.trace_id);
        Ok(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_tenant_isolation {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
struct Store;
impl Store {
    async fn list(&self, _tenant: &str) -> Vec<String> { Vec::new() }
}
async fn step(bus: &mut Bus, store: &Store) -> Outcome<Vec<String>, String> {
bus.insert(TenantId::new("tenant-a"));

// Inside transition
let Some(tenant) = bus.read::<TenantId>() else {
    return Outcome::Fault("missing tenant".to_string());
};
let data = store.list(tenant.as_str()).await;
Outcome::Next(data)
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_circuit_breaker {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
struct Breaker {
    failure_count: AtomicU64,
    threshold: u64,
}
impl Breaker {
    fn check(&self) -> Outcome<(), String> {
let failures = self.failure_count.load(Ordering::SeqCst);
if failures >= self.threshold {
    return Outcome::Fault("circuit open".to_string());
}
Outcome::Next(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_timeout {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use std::time::Duration;
use tokio::time::timeout;
async fn slow_op(input: &String) -> Result<String, std::io::Error> { Ok(input.clone()) }
async fn step(input: String) -> Outcome<String, String> {
match timeout(Duration::from_millis(500), slow_op(&input)).await {
    Ok(Ok(result)) => Outcome::Next(result),
    Ok(Err(e)) => Outcome::Fault(e.to_string()),
    Err(_) => Outcome::Fault("timed out".to_string()),
}
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod intro {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct Hello;
#[async_trait::async_trait]
impl Transition<(), String> for Hello {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(String::from("Hello"))
    }
}
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("Hello")
    .then(Hello);

Ranvier::http()
    .bind("127.0.0.1:3000")
    .route("/", axon)
    .run(())
    .await?;
Ok(())
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod tutorial {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn greet() -> Outcome<String, String> {
    Outcome::Next("Hello, Ranvier!".to_string())
}

#[transition]
async fn exclaim(state: String) -> Outcome<String, String> {
    Outcome::Next(format!("{} 🚀", state))
}
mod run {
use super::*;
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let hello = Axon::simple::<String>("HelloWorld")
        .then(greet)
        .then(exclaim);

    if hello.maybe_export_and_exit()? {
        return Ok(());
    }

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .route("/", hello)
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_http {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
async fn serve(hello_axon: Axon<(), String, String>, user_axon: Axon<(), String, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
  .bind("0.0.0.0:3000")
  .route("/", hello_axon)
  .get("/api/v1/users", user_axon)
  .run(())
  .await?;
Ok(())
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_stdlib {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
fn build() {
use ranvier::prelude::*;

Axon::<i64, i64, String>::new("LogicLoop")
  .then(FilterNode::new(|x: &i64| *x > 100))
  .then(LogNode::new("Validated input!", "info"))
  .then(MathNode::new(MathOperation::Add, 10));
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_observability {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
use ranvier_inspector::Inspector;
use ranvier_inspector::trace_store::InMemoryTraceStore;
async fn observe(axon: Axon<(), String, String>) -> Result<(), std::io::Error> {
let inspector = Inspector::new(axon.schematic().clone(), 9090)
  .with_bearer_token_from_env()
  .with_trace_store(Arc::new(InMemoryTraceStore::new(1000)));
// GET /api/v1/metrics, /api/v1/traces/stored
inspector.serve().await?;
Ok(())
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_auth {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ApiRequest;
#[derive(Clone)]
struct JwtVerifier;
#[async_trait::async_trait]
impl IamVerifier for JwtVerifier {
    async fn verify(&self, _token: &str) -> Result<IamIdentity, IamError> { Ok(IamIdentity::new("user")) }
}
#[derive(Clone)]
struct AdminDashboard;
#[async_trait::async_trait]
impl Transition<String, String> for AdminDashboard {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
fn build() {
// Guard pipeline: 4 security Transitions in one Axon
let pipeline = Axon::<ApiRequest, ApiRequest, String>::new("Guarded API")
    .then(CorsGuard::new(CorsConfig::default()))
    .then(RateLimitGuard::new(100, 60_000))
    .then(SecurityHeadersGuard::new(SecurityPolicy::new()))
    .then(IpFilterGuard::allow_list(["127.0.0.1"]));

// IAM boundary: automatic JWT verification
let admin = Axon::new("admin")
    .with_iam(IamPolicy::RequireRole("admin".into()), JwtVerifier)
    .then(AdminDashboard);
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod manual_operations {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier::prelude::*;
async fn serve(api_axon: Axon<(), String, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let config = RanvierConfig::load()?;
config.init_logging();

Ranvier::http()
    .config(&config)
    .health_endpoint("/health")
    .readiness_liveness_default()
    .request_id_layer()
    .route("/api", api_axon)
    .run(()).await?;
Ok(())
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_actix_handler {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
struct Order;
#[derive(Clone, Serialize, Deserialize)]
struct OrderResult;
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppError;
#[derive(Clone)]
struct AuthContext;
use actix_web::{web, HttpMessage, HttpRequest, HttpResponse};
use ranvier_core::{Bus, Outcome};
use ranvier_runtime::{Axon, CompletionConfirmation, ExecutionReport};

async fn create_order(
    req: HttpRequest,
    order: web::Json<Order>,
    pipeline: web::Data<Axon<Order, OrderResult, AppError, ()>>
) -> HttpResponse {
    let mut bus = Bus::new();

    if let Some(auth) = req.extensions().get::<AuthContext>() {
        bus.insert(auth.clone());
    }

    let report = pipeline.execute(order.into_inner(), &(), &mut bus).await;
    if report.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
        return HttpResponse::InternalServerError().body("Execution requires reconciliation");
    }
    // Unpersisted is intentional for this local example; require confirmed completion when recorded.
    let outcome = match report {
        ExecutionReport::Unpersisted { result, .. }
        | ExecutionReport::Recorded { result, completion: CompletionConfirmation::Confirmed, .. } => result,
        _ => return HttpResponse::InternalServerError().body("Execution requires reconciliation"),
    };
    match outcome {
        Outcome::Next(result) => HttpResponse::Ok().json(result),
        Outcome::Fault(err) => HttpResponse::BadRequest().json(err),
        _ => HttpResponse::InternalServerError().finish(),
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_actix_extractor {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
struct RequestData;
#[derive(Clone, Serialize, Deserialize)]
struct ResponseData;
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppError;
use actix_web::{http::header, web, HttpRequest, HttpResponse};
use ranvier_core::{Bus, Outcome};
use ranvier_runtime::{Axon, CompletionConfirmation, ExecutionReport};

async fn protected_handler(
    req: HttpRequest,
    data: web::Json<RequestData>,
    pipeline: web::Data<Axon<RequestData, ResponseData, AppError, ()>>
) -> HttpResponse {
    let Some(token) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return HttpResponse::Unauthorized().finish();
    };
    let mut bus = Bus::new();
    bus.insert(token.to_string());

    let report = pipeline.execute(data.into_inner(), &(), &mut bus).await;
    if report.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
        return HttpResponse::InternalServerError().body("Execution requires reconciliation");
    }
    let outcome = match report {
        ExecutionReport::Unpersisted { result, .. }
        | ExecutionReport::Recorded { result, completion: CompletionConfirmation::Confirmed, .. } => result,
        _ => return HttpResponse::InternalServerError().body("Execution requires reconciliation"),
    };
    match outcome {
        Outcome::Next(response) => HttpResponse::Ok().json(response),
        Outcome::Fault(error) => HttpResponse::BadRequest().json(error),
        _ => HttpResponse::InternalServerError().finish(),
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_axum_state {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
struct CreateUser;
#[derive(Clone, Serialize, Deserialize)]
struct User;
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppError;
use axum::{extract::State, Json, http::StatusCode, response::IntoResponse};
use std::sync::Arc;
use ranvier_core::{Bus, Outcome};
use ranvier_runtime::{Axon, CompletionConfirmation, ExecutionReport};

#[derive(Clone)]
struct AppState {
    pipeline: Axon<CreateUser, User, AppError, ()>,
}

async fn create_user_handler(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<CreateUser>
) -> impl IntoResponse {
    let mut bus = Bus::new();

    let report = state.pipeline.execute(payload, &(), &mut bus).await;
    if report.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Execution requires reconciliation").into_response();
    }
    // Unpersisted is intentional for this local example; require confirmed completion when recorded.
    let outcome = match report {
        ExecutionReport::Unpersisted { result, .. }
        | ExecutionReport::Recorded { result, completion: CompletionConfirmation::Confirmed, .. } => result,
        _ => return (StatusCode::INTERNAL_SERVER_ERROR, "Execution requires reconciliation").into_response(),
    };
    match outcome {
        Outcome::Next(user) => (StatusCode::CREATED, Json(user)).into_response(),
        Outcome::Fault(err) => (StatusCode::BAD_REQUEST, Json(err)).into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_axum_extractor {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use ranvier_core::{Bus, Outcome};
use ranvier_runtime::{Axon, CompletionConfirmation, ExecutionReport};
#[derive(Clone, Serialize, Deserialize)]
struct RequestData;
#[derive(Clone, Serialize, Deserialize)]
struct ResponseData;
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppError;
#[derive(Clone)]
struct AppState {
    pipeline: Axon<RequestData, ResponseData, AppError, ()>,
}
use axum::{
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};

async fn protected_handler(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Json(data): Json<RequestData>
) -> impl IntoResponse {
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let mut bus = Bus::new();
    bus.insert(token.to_string());

    let report = state.pipeline.execute(data, &(), &mut bus).await;
    if report.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Execution requires reconciliation").into_response();
    }
    let outcome = match report {
        ExecutionReport::Unpersisted { result, .. }
        | ExecutionReport::Recorded { result, completion: CompletionConfirmation::Confirmed, .. } => result,
        _ => return (StatusCode::INTERNAL_SERVER_ERROR, "Execution requires reconciliation").into_response(),
    };
    match outcome {
        Outcome::Next(response) => (StatusCode::OK, Json(response)).into_response(),
        Outcome::Fault(error) => (StatusCode::BAD_REQUEST, Json(error)).into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
}
