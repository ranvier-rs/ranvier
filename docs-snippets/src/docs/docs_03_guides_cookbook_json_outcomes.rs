// Generated from docs/03_guides/cookbook_json_outcomes.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_json_outcomes.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct HealthResponse {
    status: String,
    version: String,
}

let health = Axon::simple::<String>("health").then(HealthCheck);

Ranvier::http()
    .get_json_out("/api/health", health)  // Outcome<HealthResponse, String> → JSON
    .run(())
    .await?;
#[derive(Clone)]
struct HealthCheck;
#[async_trait::async_trait]
impl ranvier_core::Transition<(), HealthResponse> for HealthCheck {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _resources: &(), _bus: &mut ranvier_core::Bus) -> ranvier_core::Outcome<HealthResponse, String> { todo!() }
}
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
#[derive(Serialize, Deserialize, JsonSchema)]
struct CreateItemInput {
    name: String,
    price: f64,
}

#[derive(Serialize, Deserialize)]
struct Item {
    id: String,
    name: String,
    price: f64,
}

let create = Axon::typed::<CreateItemInput, String>("create").then(CreateItem);

Ranvier::http()
    .post_typed_json_out("/api/items", create)
    .run(())
    .await?;
#[derive(Clone)]
struct CreateItem;
#[async_trait::async_trait]
impl ranvier_core::Transition<CreateItemInput, Item> for CreateItem {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: CreateItemInput, _resources: &(), _bus: &mut ranvier_core::Bus) -> ranvier_core::Outcome<Item, String> { todo!() }
}
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
#[derive(Serialize, Deserialize)]
struct DeleteResult { deleted: bool, id: String }

let delete = Axon::simple::<String>("delete").then(DeleteItem);

Ranvier::http()
    .delete_json_out("/api/items/:id", delete)
    .run(())
    .await?;
#[derive(Clone)]
struct DeleteItem;
#[async_trait::async_trait]
impl ranvier_core::Transition<(), DeleteResult> for DeleteItem {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _resources: &(), _bus: &mut ranvier_core::Bus) -> ranvier_core::Outcome<DeleteResult, String> { todo!() }
}
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use uuid::Uuid;
fn _example(bus: &Bus) -> Result<(), String> {
use ranvier_http::BusHttpExt;  // or via prelude

// Path parameter: /api/items/:id
let id: Uuid = bus.path_param("id")?;  // Result<T: FromStr, String>

// Query parameter: /api/items?page=2
let page: Option<i64> = bus.query_param("page");  // Option<T: FromStr>

// Query with default: /api/items?per_page=10
let per_page: i64 = bus.query_param_or("per_page", 10);  // T: FromStr
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) -> Outcome<(), String> {
// BEFORE (v0.42): manual PathParams extraction
let id: u64 = match bus.read::<PathParams>().and_then(|p| p.get("id")) {
    Some(raw) => match raw.parse() {
        Ok(id) => id,
        Err(_) => return Outcome::Fault("Invalid ID".into()),
    },
    None => return Outcome::Fault("Missing ID".into()),
};

// AFTER (v0.43): BusHttpExt::path_param()
let id: u64 = match bus.path_param("id") {
    Ok(id) => id,
    Err(e) => return Outcome::Fault(e),
};
Outcome::next(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Result<(), String> {
// BEFORE: read() returns Option<&T>, need .cloned()
let pool = bus.read::<PgPool>().cloned()
    .ok_or_else(|| "PgPool not in Bus")?;
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Outcome<(), String> {
// AFTER: get_cloned() returns Result<T, BusAccessError>
let pool = bus.get_cloned::<PgPool>().expect("PgPool");

// Or with try_outcome! for Outcome context:
let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool not in Bus");
Outcome::next(())
}
}

// docs/03_guides/cookbook_json_outcomes.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(serde::Serialize)]
struct Report { title: String, count: u32 }
struct BuildReport;
use ranvier_http::prelude::json_outcome;

#[async_trait]
impl Transition<(), String> for BuildReport {
    type Error = String;
    type Resources = ();

    async fn run(&self, _input: (), _res: &(), _bus: &mut Bus) -> Outcome<String, String> {
        let report = Report { title: "demo".into(), count: 3 };
        json_outcome(&report)  // Outcome<String, String>
    }
}
}

// docs/03_guides/cookbook_json_outcomes.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(outcome: Outcome<serde_json::Value, String>) {
use ranvier_http::outcome_to_json_response;

let response: HttpResponse = outcome_to_json_response(outcome);
// Next(T) → 200 OK with JSON
// Fault(E) → 500 with debug message
}
}
