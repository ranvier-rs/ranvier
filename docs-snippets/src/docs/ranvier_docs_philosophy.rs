// Generated from ranvier/docs/PHILOSOPHY.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/PHILOSOPHY.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { body: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ValidRequest { body: String }
impl From<Request> for ValidRequest {
    fn from(req: Request) -> Self { Self { body: req.body } }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { EmptyBody, Compute(String) }
async fn compute(input: &ValidRequest) -> Result<String, AppError> {
    Ok(input.body.clone())
}
fn _example() {
use ranvier::prelude::*;

#[transition]
async fn validate_input(req: Request) -> Outcome<ValidRequest, AppError> {
    if req.body.is_empty() {
        return Outcome::fault(AppError::EmptyBody);
    }
    Outcome::next(ValidRequest::from(req))
}

#[transition]
async fn process(input: ValidRequest) -> Outcome<Response, AppError> {
    // Business logic here
    match compute(&input).await {
        Ok(result) => Outcome::next(Response::new(result)),
        Err(error) => Outcome::fault(error),
    }
}

// Compose:
let pipeline = Axon::typed::<Request, AppError>("request-pipeline")
    .then(validate_input)
    .then(process);
}
}

// ranvier/docs/PHILOSOPHY.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct UserId(u64);
struct User { name: String }
struct Profile;
struct EnrichedUser { user: User, profile: Profile }
#[derive(Debug)]
struct DbError;
#[derive(Debug)]
struct AppError;
impl From<DbError> for AppError {
    fn from(_: DbError) -> Self { AppError }
}
struct Database;
impl Database {
    async fn get_user(&self, id: UserId) -> Result<User, DbError> { todo!(); }
    async fn fetch_profile(&self, user: &User) -> Result<Profile, DbError> { todo!(); }
}
// Transition returns Outcome
#[transition]
async fn fetch_user(id: UserId, db: &Database) -> Outcome<User, AppError> {
    match db.get_user(id).await {
        Ok(user) => Outcome::next(user),
        Err(e) => Outcome::fault(AppError::from(e)),
    }
}

// The previous step's Next value becomes this step's input
#[transition]
async fn enrich_user(user: User, db: &Database) -> Outcome<EnrichedUser, AppError> {
    let profile = match db.fetch_profile(&user).await {
        Ok(profile) => profile,
        Err(e) => return Outcome::fault(AppError::from(e)),
    };
    Outcome::next(EnrichedUser { user, profile })
}
}

// ranvier/docs/PHILOSOPHY.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { MissingToken, InvalidToken, Unauthorized }
fn extract_token(req: &Request) -> Option<&str> { req.authorization.as_deref() }
async fn validate(token: &str) -> Result<AuthContext, AuthError> { todo!(); }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    let Some(token) = extract_token(&req) else {
        return Outcome::fault(AuthError::MissingToken);
    };
    let auth = match validate(token).await {
        Ok(auth) => auth,
        Err(e) => return Outcome::fault(e),
    };
    // Store AuthContext in the Bus for downstream transitions
    bus.insert(auth);
    Outcome::next(req)
}

#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Read AuthContext from the Bus (by type)
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Unauthorized),
    }
}

#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> {
    // AuthContext from the Bus, the request as the input
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(AuthError::Unauthorized);
    };
    Outcome::next(Response::new(format!("Hello, {}", auth.subject)))
}
}

// ranvier/docs/PHILOSOPHY.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { MissingToken, InvalidToken, Unauthorized }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> { todo!(); }
async fn _example(request: Request) -> Result<(), Box<dyn std::error::Error>> {
// Build a circuit
let pipeline = Axon::typed::<Request, AuthError>("admin-request")
    .then(authenticate)
    .then(authorize)
    .then(handle_request);

// Execute
let mut bus = Bus::new();
let report = pipeline.execute(request, &(), &mut bus).await;

// Export the Schematic to JSON (for VSCode visualization)
let json = serde_json::to_string_pretty(pipeline.schematic())?;
std::fs::write("schematic.json", json)?;
Ok(())
}
}

// ranvier/docs/PHILOSOPHY.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
// ❌ Confusion in a flexible framework:
// "Do I use middleware? Extractors? Guards? Service layers?"

// ✅ Clarity in Ranvier:
// "Write a Transition. Chain with .then(). Done."
#[transition]
async fn my_logic(input: Input) -> Outcome<Output, Error> {
    // Business logic here
    let output = Output::from(input);
    Outcome::next(output)
}
}

// ranvier/docs/PHILOSOPHY.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct Request;
struct Response;
impl From<Request> for Response {
    fn from(_: Request) -> Self { Response }
}
#[derive(Debug)]
struct AppError;
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
use ranvier::prelude::*;

// Tower handles infrastructure (CORS, tracing, timeouts)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .service(ranvier_handler);

// Ranvier handles business logic (inside ranvier_handler)
#[transition]
async fn business_logic(req: Request) -> Outcome<Response, AppError> {
    // Pure business logic, no infrastructure concerns
    Outcome::next(Response::from(req))
}
}
}

// ranvier/docs/PHILOSOPHY.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug)]
enum Error { Unauthenticated }
fn legacy_auth_check(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_pipeline;
fn _example() {
// Legacy Tower auth layer (keep it, it works)
let auth_layer = ValidateRequestHeaderLayer::custom(legacy_auth_check);

// New Ranvier business logic (get visualization)
#[transition]
async fn new_feature(_input: (), bus: &mut Bus) -> Outcome<Response, Error> {
    // Modern code with Schematic visualization
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(Error::Unauthenticated);
    };
    Outcome::next(Response::new(format!("Hello, {}", auth.subject)))
}

// Combine (ranvier_pipeline: your Tower service that runs a Ranvier Axon,
// your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(auth_layer)  // Tower (legacy)
    .service(ranvier_pipeline);  // Ranvier (new)
}
}

// ranvier/docs/PHILOSOPHY.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use axum::extract::State;
use std::sync::Arc;
// Axum route that calls Ranvier
async fn axum_handler(
    State(pipeline): State<Arc<Axon<String, String, String>>>,
    body: String,
) -> String {
    let mut bus = Bus::new();
    match pipeline.execute(body, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(reply), .. } => reply,
        _ => "pipeline did not complete".to_string(),
    }
}
}

// ranvier/docs/PHILOSOPHY.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)]
struct User { id: i64, name: String }
struct UserId(i64);
#[transition]
async fn fetch_user(id: UserId, pool: &PgPool) -> Outcome<User, String> {
    // Use sqlx, diesel, sea-orm, whatever you want
    let user = try_outcome!(sqlx::query_as("SELECT ...").fetch_one(pool).await);
    Outcome::next(user)
}
}

// ranvier/docs/PHILOSOPHY.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order { items: Vec<String> }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ValidOrder { items: Vec<String> }
impl From<Order> for ValidOrder {
    fn from(order: Order) -> Self { Self { items: order.items } }
}
#[derive(Clone)]
struct TaxRate(f64);
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct TaxedOrder { items: Vec<String>, tax_rate: f64 }
impl TaxedOrder {
    fn new(order: ValidOrder, rate: TaxRate) -> Self { Self { items: order.items, tax_rate: rate.0 } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum OrderError { EmptyOrder, MissingTaxRate }
#[transition]
async fn apply_discount(order: TaxedOrder) -> Outcome<TaxedOrder, OrderError> { todo!(); }
fn _example() {
// ✅ Core: Business logic as Transition
#[transition]
async fn validate_order(order: Order) -> Outcome<ValidOrder, OrderError> {
    if order.items.is_empty() {
        return Outcome::fault(OrderError::EmptyOrder);
    }
    Outcome::next(ValidOrder::from(order))
}

// ✅ Core: State in Bus
#[transition]
async fn calculate_tax(order: ValidOrder, bus: &mut Bus) -> Outcome<TaxedOrder, OrderError> {
    // tax_rate read from the Bus
    let Ok(tax_rate) = bus.get_cloned::<TaxRate>() else {
        return Outcome::fault(OrderError::MissingTaxRate);
    };
    Outcome::next(TaxedOrder::new(order, tax_rate))
}

// ✅ Core: Composition with Axon
let pipeline = Axon::typed::<Order, OrderError>("order")
    .then(validate_order)
    .then(calculate_tax)
    .then(apply_discount);
}
}

// ranvier/docs/PHILOSOPHY.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::sync::Mutex;
use ranvier::prelude::AuthContext;
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
// ❌ Don't: Regular function instead of Transition
async fn my_logic(input: Input) -> Result<Output, Error> {
    // Won't appear in Schematic, can't compose with .then()
    Ok(Output::from(input))
}

// ❌ Don't: Global state instead of Bus
static AUTH: Mutex<Option<AuthContext>> = Mutex::new(None);
// Implicit dependencies, not testable, not visualized
}

// ranvier/docs/PHILOSOPHY.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)]
struct User { id: i64, name: String }
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
// ✅ Edge: Tower middleware
use tower::ServiceBuilder;
use tower_http::cors::CorsLayer;

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .service(ranvier_handler);

// ✅ Edge: sqlx for database
#[transition]
async fn fetch_user(id: i64, pool: &PgPool) -> Outcome<User, String> {
    let user = try_outcome!(
        sqlx::query_as("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
    );
    Outcome::next(user)
}

// ✅ Edge: redis for caching
use redis::AsyncCommands;

#[transition]
async fn get_cached(key: String, cache: &redis::Client) -> Outcome<String, String> {
    let mut conn = try_outcome!(cache.get_multiplexed_async_connection().await);
    let value: String = try_outcome!(conn.get(&key).await);
    Outcome::next(value)
}
}
}

// ranvier/docs/PHILOSOPHY.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
struct Request;
#[derive(Debug)]
enum AuthError { Unauthorized }
fn verify_bearer(req: &Request) -> Option<AuthContext> { todo!(); }
fn check_authorization(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
// Option A: Transition (Ranvier way, visualized)
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Appears in Schematic graph
    let Some(auth) = verify_bearer(&req) else {
        return Outcome::fault(AuthError::Unauthorized);
    };
    bus.insert(auth);
    Outcome::next(req)
}

// Option B: Tower (ecosystem way, not visualized)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(ValidateRequestHeaderLayer::custom(check_authorization))
    .service(ranvier_handler);
}
}

// ranvier/docs/PHILOSOPHY.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::path::{Path, PathBuf};
struct Config { text: String }
#[derive(Debug)]
struct LoadError(std::io::Error);
impl From<std::io::Error> for LoadError {
    fn from(error: std::io::Error) -> Self { LoadError(error) }
}
#[derive(Debug)]
struct AppError(LoadError);
impl From<LoadError> for AppError {
    fn from(error: LoadError) -> Self { AppError(error) }
}
// Helper function (outside Transition) — Result OK
fn parse_config(path: &Path) -> Result<Config, LoadError> {
    let text = std::fs::read_to_string(path)?;
    Ok(Config { text })
}

// Transition (core) — Outcome required
#[transition]
async fn load_config(path: PathBuf) -> Outcome<Config, AppError> {
    // Convert Result → Outcome at the boundary
    match parse_config(&path) {
        Ok(config) => Outcome::next(config),
        Err(e) => Outcome::fault(AppError::from(e)),
    }
}
}

// ranvier/docs/PHILOSOPHY.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use axum::extract::State;
use std::sync::Arc;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized }
#[derive(Clone)]
struct AppState { pool: sqlx::PgPool, pipeline: Arc<Axon<Request, Response, AppError>> }
// Request-scoped: Bus (changes per request)
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<Response, AppError> {
    // auth, tenant from Bus
    let (Ok(auth), Ok(tenant)) = (bus.get_cloned::<AuthContext>(), bus.get_cloned::<TenantId>()) else {
        return Outcome::fault(AppError::Unauthorized);
    };
    Outcome::next(Response::new(format!("{} @ {}", auth.subject, tenant.as_str())))
}

// Global shared: Axum State (same for all requests)
async fn axum_route(State(state): State<AppState>) -> String {
    // pool, pipeline shared across requests
    let AppState { pool, pipeline } = state;
    format!("pool size: {}", pool.size())
}
}

// ranvier/docs/PHILOSOPHY.md block 16
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { InvalidToken, NoSubscription, Forbidden }
fn verify_token(req: &Request) -> Option<AuthContext> { todo!(); }
#[transition]
async fn handle_request(req: Request) -> Outcome<Response, AuthError> { todo!(); }
fn require_secret_token(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
// Simple case: Tower middleware (not visualized)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(ValidateRequestHeaderLayer::custom(require_secret_token))
    .service(ranvier_handler);

// Complex case: Transitions (visualized), sharing AuthContext through the Bus
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    let Some(auth) = verify_token(&req) else {
        return Outcome::fault(AuthError::InvalidToken);
    };
    bus.insert(auth);
    Outcome::next(req)
}

#[transition]
async fn check_subscription(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("subscriber") => Outcome::next(req),
        _ => Outcome::fault(AuthError::NoSubscription),
    }
}

#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Forbidden),
    }
}

let pipeline = Axon::typed::<Request, AuthError>("protected")
    .then(authenticate)
    .then(check_subscription)
    .then(authorize)
    .then(handle_request);
}
}

// ranvier/docs/PHILOSOPHY.md block 17
#[rustfmt::skip]
mod b17 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
use tower::ServiceBuilder;
use tower_http::cors::{CorsLayer, Any};

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
    )
    .service(ranvier_handler);
}
}

// ranvier/docs/PHILOSOPHY.md block 18
#[rustfmt::skip]
mod b18 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)]
struct User { id: i64, name: String }
#[derive(Clone)]
struct Amount(i64);
// Use any DB library inside a Transition
#[transition]
async fn fetch_user(id: i64, pool: &PgPool) -> Outcome<User, String> {
    let user = try_outcome!(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
    );
    Outcome::next(user)
}

#[transition]
async fn update_balance(user: User, pool: &PgPool, bus: &mut Bus) -> Outcome<User, String> {
    // Appears in Schematic: fetch_user → update_balance
    let amount = bus.get_cloned::<Amount>().map(|a| a.0).unwrap_or(0);
    try_outcome!(
        sqlx::query("UPDATE users SET balance = balance + $1 WHERE id = $2")
            .bind(amount)
            .bind(user.id)
            .execute(pool)
            .await
    );
    Outcome::next(user)
}
}

// ranvier/docs/PHILOSOPHY.md block 19
#[rustfmt::skip]
mod b19 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use tower::ServiceBuilder;
#[derive(Debug)]
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
use tower_http::trace::TraceLayer;

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(TraceLayer::new_for_http())  // Automatic tracing
    .service(ranvier_handler);

// Or manual instrumentation inside Transition:
#[transition]
async fn process(input: Input) -> Outcome<Output, Error> {
    tracing::info!("Processing input: {:?}", input);
    // ...
    Outcome::next(Output::from(input))
}
}
}

// ranvier/docs/PHILOSOPHY.md block 20
#[rustfmt::skip]
mod b20 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ChatMessage { text: String }
fn _example(message_pipeline: Axon<ChatMessage, ChatMessage, String>) {
// The HTTP ingress upgrades HTTP → WebSocket
let ingress = Ranvier::http::<()>().ws("/ws", move |mut socket, _resources, _bus| {
    let message_pipeline = message_pipeline.clone();
    async move {
        // Inside WebSocket handler:
        while let Ok(Some(msg)) = socket.next_json::<ChatMessage>().await {
            // Ranvier Transition processes each message
            let mut bus = Bus::new();
            let report = message_pipeline.execute(msg, &(), &mut bus).await;
            if let ExecutionReport::Unpersisted { result: Outcome::Next(reply), .. } = report {
                if socket.send_json(&reply).await.is_err() {
                    break;
                }
            }
        }
    }
});
}
}

// ranvier/docs/PHILOSOPHY.md block 21
#[rustfmt::skip]
mod b21 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer, validate_request::ValidateRequestHeaderLayer};
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug)]
struct Error;
fn existing_auth_check(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct tower_router;
fn _example() {
// Week 1: Keep ALL Tower layers, add Ranvier for ONE new endpoint
let existing_tower_app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(ValidateRequestHeaderLayer::custom(existing_auth_check))
    .layer(TraceLayer::new_for_http())
    .service(tower_router);  // Keep existing

// Add Ranvier handler for new feature
#[transition]
async fn new_feature(_input: ()) -> Outcome<Response, Error> {
    // New code uses Ranvier
    Outcome::next(Response::new("new feature".to_string()))
}

// Week 2-4: Convert more endpoints to Ranvier
// Week 5+: Optionally convert Tower auth to Ranvier Transition
}
}

// ranvier/docs/PHILOSOPHY.md block 22
#[rustfmt::skip]
mod b22 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use actix_web::{web, App, HttpServer, HttpResponse};
use ranvier::prelude::*;

// Ranvier transition
#[transition]
async fn process(body: String) -> Outcome<String, String> {
    // Business logic
    Outcome::next(body.to_uppercase())
}

// actix handler calls Ranvier
async fn actix_handler(body: String) -> HttpResponse {
    let pipeline = Axon::typed::<String, String>("uppercase").then(process);
    let mut bus = Bus::new();
    match pipeline.execute(body, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => {
            HttpResponse::Ok().body(result)
        }
        _ => HttpResponse::InternalServerError().body("pipeline did not complete"),
    }
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        App::new().route("/", web::post().to(actix_handler))
    }).bind("127.0.0.1:8080")?.run().await
}
}

// ranvier/docs/PHILOSOPHY.md block 23
#[rustfmt::skip]
mod b23 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn process(body: String) -> Outcome<String, String> { todo!(); }
use axum::{Router, routing::post, extract::State};
use std::sync::Arc;

// Ranvier pipeline as shared state
#[tokio::main]
async fn main() -> std::io::Result<()> {
    let pipeline = Arc::new(Axon::typed::<String, String>("uppercase").then(process));

    let app = Router::new()
        .route("/", post(axum_handler))
        .with_state(pipeline);

    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app).await
}

async fn axum_handler(State(pipeline): State<Arc<Axon<String, String, String>>>, body: String) -> String {
    let mut bus = Bus::new();
    match pipeline.execute(body, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => result,
        _ => "pipeline did not complete".to_string(),
    }
}
}

// ranvier/docs/PHILOSOPHY.md block 24
#[rustfmt::skip]
mod b24 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order;
#[transition]
async fn validate_order(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn check_inventory(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn check_fraud(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn calculate_tax(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn apply_discount(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn charge_payment(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn create_shipment(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn send_confirmation(order: Order) -> Outcome<Order, String> { todo!(); }
fn _example() {
// Complex business logic in Ranvier
let order_pipeline = Axon::typed::<Order, String>("order")
    .then(validate_order)
    .parallel(
        vec![Arc::new(check_inventory), Arc::new(check_fraud)],
        ParallelStrategy::AllMustSucceed,
    )
    .then(calculate_tax)
    .then(apply_discount)
    .then(charge_payment)
    .then(create_shipment)
    .then(send_confirmation);

// Serve with any HTTP framework
// - Hyper: ranvier-http
// - Axum: State(Arc::new(order_pipeline))
// - actix: web::Data<Axon<..>>
// - Tower: ServiceBuilder::service(ranvier_adapter)
}
}

// ranvier/docs/PHILOSOPHY.md block 25
#[rustfmt::skip]
mod b25 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, validate_request::ValidateRequestHeaderLayer};
fn require_secret_token(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct simple_handler;
fn _example() {
// Just use Tower
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(ValidateRequestHeaderLayer::custom(require_secret_token))
    .service(simple_handler);
}
}

// ranvier/docs/PHILOSOPHY.md block 27
#[rustfmt::skip]
mod b27 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
use ranvier::prelude::*;
use jsonwebtoken::{decode, DecodingKey, Validation};
use serde::{Deserialize, Serialize};

// Domain types (JWT claims; Ranvier's AuthContext is stored in the Bus)
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Claims {
    sub: String,
    roles: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, thiserror::Error)]
enum AuthError {
    #[error("Missing authorization header")]
    MissingHeader,
    #[error("Invalid token: {0}")]
    InvalidToken(String),
    #[error("Unauthorized: requires role {0}")]
    Unauthorized(String),
}

// Transition 1: Extract and validate JWT
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Extract Authorization header
    let Some(header) = req.authorization.as_deref() else {
        return Outcome::fault(AuthError::MissingHeader);
    };
    let Some(token) = header.strip_prefix("Bearer ") else {
        return Outcome::fault(AuthError::InvalidToken("Invalid format".into()));
    };

    // Validate JWT
    let secret = std::env::var("JWT_SECRET").expect("JWT_SECRET not set");
    let key = DecodingKey::from_secret(secret.as_bytes()).expect("JWT_SECRET is a valid HMAC key");
    let claims = match decode::<Claims>(token, &key, &Validation::default()) {
        Ok(data) => data.claims,
        Err(e) => return Outcome::fault(AuthError::InvalidToken(e.to_string())),
    };

    // Store AuthContext in the Bus for downstream transitions
    bus.insert(AuthContext::new(claims.sub, claims.roles, AuthScheme::Bearer));
    Outcome::next(req)
}

// Transition 2: Check role-based authorization
#[transition]
async fn authorize_admin(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Read AuthContext from the Bus
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.roles.iter().any(|role| role == "admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Unauthorized("admin".into())),
    }
}

// Transition 3: Audit log (optional)
#[transition]
async fn audit_log(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    if let Ok(auth) = bus.get_cloned::<AuthContext>() {
        tracing::info!(
            user_id = %auth.subject,
            path = %req.path,
            "Authenticated request"
        );
    }
    Outcome::next(req)
}

// Transition 4: Business logic
#[transition]
async fn protected_handler(_req: Request, bus: &mut Bus) -> Outcome<String, AuthError> {
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(AuthError::MissingHeader);
    };
    Outcome::next(format!("Hello, {}! Roles: {:?}", auth.subject, auth.roles))
}

// Compose pipeline
fn main() {
    let admin_pipeline = Axon::typed::<Request, AuthError>("admin")
        .then(authenticate)
        .then(authorize_admin)
        .then(audit_log)
        .then(protected_handler);

    // Visualize in VSCode:
    // authenticate → authorize_admin → audit_log → protected_handler
    //                  ↓ (if unauthorized)
    //                401 Unauthorized
}
}

// ranvier/docs/PHILOSOPHY.md block 28
#[rustfmt::skip]
mod b28 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ranvier_handler;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
use http::{Request, Response, StatusCode};
use hyper::body::Incoming;

// Tower request validator
fn validate_api_key(request: &mut Request<Incoming>) -> Result<(), Response<String>> {
    let key = request.headers()
        .get("X-API-Key")
        .and_then(|value| value.to_str().ok());

    if key != Some("secret-key-123") {
        let mut response = Response::new("Invalid API key".to_string());
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        return Err(response);
    }

    Ok(())
}

// Ranvier handler (business logic)
#[transition]
async fn business_logic(_req: ()) -> Outcome<String, String> {
    // Tower already validated API key
    Outcome::next("Authenticated!".to_string())
}

fn main() {
    // Tower handles auth (not in Schematic)
    // ranvier_handler: your Tower service that runs a Ranvier Axon
    // (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
    let app = ServiceBuilder::new()
        .layer(ValidateRequestHeaderLayer::custom(validate_api_key))
        .service(ranvier_handler);

    // Ranvier handles business logic (in Schematic)
}
}

// ranvier/docs/PHILOSOPHY.md block 29
#[rustfmt::skip]
mod b29 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { Unauthorized }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn authorize_admin(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn audit_log(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn protected_handler(req: Request, bus: &mut Bus) -> Outcome<String, AuthError> { todo!(); }
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
use std::time::Duration;
use tower::{ServiceBuilder, limit::RateLimitLayer};
use tower_http::cors::CorsLayer;

// Ranvier handles business logic (visualized)
let admin_pipeline = Axon::typed::<Request, AuthError>("admin")
    .then(authenticate)
    .then(authorize_admin)
    .then(audit_log)
    .then(protected_handler);
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))

// Tower handles infrastructure
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())  // Infrastructure: CORS
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))  // Infrastructure: Rate limit
    .service(ranvier_handler);
}
}

// ranvier/docs/PHILOSOPHY.md block 30
#[rustfmt::skip]
mod b30 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Discount(u8);
impl Discount {
    fn percent(value: u8) -> Self { Discount(value) }
    fn none() -> Self { Discount(0) }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order { discount: Option<Discount> }
impl Order {
    fn with_discount(self, discount: Discount) -> Self { Order { discount: Some(discount) } }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ShipmentId(String);
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Invalid }
fn _example() {
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }

#[transition]
async fn parse_order(req: Request, bus: &mut Bus) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn check_inventory(order: Order) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn calculate_tax(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> {
    // Tax rate depends on user's location (AuthContext from the Bus)
    todo!()
}

#[transition]
async fn apply_discount(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> {
    // VIP users get 10% off
    let is_vip = bus
        .get_cloned::<AuthContext>()
        .is_ok_and(|auth| auth.roles.iter().any(|role| role == "vip"));
    if is_vip {
        Outcome::next(order.with_discount(Discount::percent(10)))
    } else {
        Outcome::next(order.with_discount(Discount::none()))
    }
}

#[transition]
async fn charge_payment(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn create_shipment(order: Order, bus: &mut Bus) -> Outcome<ShipmentId, AppError> { todo!(); }

let pipeline = Axon::typed::<Request, AppError>("checkout")
    .then(authenticate)
    .then(parse_order)
    .then(check_inventory)
    .then(calculate_tax)
    .then(apply_discount)
    .then(charge_payment)
    .then(create_shipment);
}
}
