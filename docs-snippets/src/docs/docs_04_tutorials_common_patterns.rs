// Generated from docs/04_tutorials/common_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/common_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_macros::transition;
use serde::Deserialize;

#[derive(Deserialize, Clone)]
struct CreateUserRequest {
    name: String,
    email: String,
}

#[transition]
async fn validate_create_user(
    _input: (),
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<CreateUserRequest, String> {
    let Ok(req) = bus.get_cloned::<CreateUserRequest>() else {
        return Outcome::Fault("missing request body".to_string());
    };

    if req.name.is_empty() {
        return Outcome::Fault("name is required".to_string());
    }
    if !req.email.contains('@') {
        return Outcome::Fault("invalid email".to_string());
    }

    Outcome::Next(req)
}

// Pipeline: validate first, then process
// Axon::new("create-user").then(validate_create_user).then(create_user_in_db)
}

// docs/04_tutorials/common_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct User;
async fn db_find_user(user_id: u64) -> Option<User> { todo!() }
use thiserror::Error;

#[derive(Debug, Error)]
enum ApiError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unauthorized")]
    Unauthorized,
    #[error("validation failed: {0}")]
    Validation(String),
}

#[transition]
async fn find_user(
    user_id: u64,
    _resources: &(),
    _bus: &mut Bus,
) -> Outcome<User, ApiError> {
    match db_find_user(user_id).await {
        Some(user) => Outcome::Next(user),
        None => Outcome::Fault(ApiError::NotFound(format!("user {user_id}"))),
    }
}
}

// docs/04_tutorials/common_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
// Writer: set correlation ID early in the pipeline
#[transition]
async fn inject_correlation_id(
    input: (),
    _: &(),
    bus: &mut Bus,
) -> Outcome<(), anyhow::Error> {
    let id = uuid::Uuid::new_v4().to_string();
    bus.insert(id.clone()); // store in Bus by type (String)
    tracing::info!(correlation_id = %id, "request started");
    Outcome::Next(())
}

// Reader: any later Transition can access it
#[transition]
async fn process_with_correlation(
    data: String,
    _: &(),
    bus: &mut Bus,
) -> Outcome<String, anyhow::Error> {
    let correlation_id = bus.get_cloned::<String>().unwrap_or_default();
    Outcome::Next(format!("{data} [{correlation_id}]"))
}
}

// docs/04_tutorials/common_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_macros::transition;

#[transition]
async fn process_payment(
    amount: f64,
    _: &(),
    _: &mut Bus,
) -> Outcome<String, anyhow::Error> {
    if amount <= 0.0 {
        return Outcome::Fault(anyhow::anyhow!("invalid amount"));
    }
    if amount > 10_000.0 {
        // Take the "high_value" branch
        return Outcome::branch("high_value", Some(serde_json::json!({ "flagged": amount })));
    }
    Outcome::Next(format!("processed: {amount}"))
}

// In Axon wiring, record the branch in the schematic:
// axon.branch("high_value", "manual review")
}

// docs/04_tutorials/common_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
struct Config;
#[derive(sqlx::FromRow)]
struct User { id: i64 }
#[derive(Clone)]
struct AppResources {
    db_pool: sqlx::PgPool,
    config: Arc<Config>,
    http_client: reqwest::Client,
}

// The &AppResources parameter determines Transition::Resources.
#[transition]
async fn fetch_user_from_db(
    user_id: u64,
    resources: &AppResources,
    _bus: &mut Bus,
) -> Outcome<User, String> {
    let user = try_outcome!(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(user_id as i64)
            .fetch_one(&resources.db_pool)
            .await
    );
    Outcome::Next(user)
}
}

// docs/04_tutorials/common_patterns.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone)]
struct AppResources;
async fn _example(
    api_token: String,
    list_users_axon: ranvier::Axon<(), String, String, AppResources>,
    resources: AppResources,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

Ranvier::http::<AppResources>()
    .bind("0.0.0.0:3000")
    // Guards run in registration order, after Bus injection and before the circuit
    .guard(RequestIdGuard::<()>::new())
    .guard(AuthGuard::<()>::bearer(vec![api_token]))
    .guard(RateLimitGuard::<()>::new(100, 60_000)) // 100 requests per minute
    .group("/api", |api| api.get("/users", list_users_axon))
    .run(resources)
    .await?;
Ok(())
}
}

// docs/04_tutorials/common_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct AppResources;
impl AppResources { async fn new() -> anyhow::Result<Self> { todo!() } }
use ranvier_core::prelude::*;
use ranvier_runtime::{Axon, ExecutionReport};
use tokio::time::{interval, Duration};

#[derive(Clone)]
struct ScheduledTask;

#[async_trait::async_trait]
impl Transition<u64, String> for ScheduledTask {
    type Error = String;
    type Resources = AppResources;

    async fn run(&self, tick: u64, resources: &AppResources, _: &mut Bus)
        -> Outcome<String, String>
    {
        tracing::info!(tick, "running scheduled task");
        // do work...
        Outcome::Next(format!("tick {tick} complete"))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let pipeline = Axon::<u64, u64, String, AppResources>::new("scheduler")
        .then(ScheduledTask);

    let mut ticker = interval(Duration::from_secs(60));
    let mut bus = Bus::new();
    let resources = AppResources::new().await?;

    let mut tick = 0u64;
    loop {
        ticker.tick().await;
        tick += 1;
        if let ExecutionReport::Unpersisted { result: Outcome::Fault(e), .. } =
            pipeline.execute(tick, &resources, &mut bus).await
        {
            tracing::error!("scheduled task failed: {e}");
        }
    }
}
}

// docs/04_tutorials/common_patterns.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct User;
#[derive(serde::Serialize, serde::Deserialize)]
struct Order;
#[derive(serde::Serialize, serde::Deserialize)]
struct Notification;
struct AppResources;
struct Dashboard { user: User, orders: Vec<Order>, notifications: Vec<Notification> }
struct DashboardPipelines {
    user: Axon<u64, User, String, AppResources>,
    orders: Axon<u64, Vec<Order>, String, AppResources>,
    notifications: Axon<u64, Vec<Notification>, String, AppResources>,
}
use tokio::join;

async fn fetch_dashboard_data(
    user_id: u64,
    resources: &AppResources,
    pipelines: &DashboardPipelines,
) -> anyhow::Result<Dashboard> {
    // Each pipeline gets its own Bus
    let (mut user_bus, mut orders_bus, mut notifications_bus) = (Bus::new(), Bus::new(), Bus::new());

    // Run 3 pipelines in parallel
    let (user, orders, notifications) = join!(
        pipelines.user.execute(user_id, resources, &mut user_bus),
        pipelines.orders.execute(user_id, resources, &mut orders_bus),
        pipelines.notifications.execute(user_id, resources, &mut notifications_bus),
    );

    Ok(Dashboard {
        user: next_value(user)?,
        orders: next_value(orders)?,
        notifications: next_value(notifications)?,
    })
}

fn next_value<T>(report: ExecutionReport<Outcome<T, String>>) -> anyhow::Result<T> {
    match report {
        ExecutionReport::Unpersisted { result: Outcome::Next(value), .. } => Ok(value),
        _ => anyhow::bail!("pipeline did not complete"),
    }
}
}
