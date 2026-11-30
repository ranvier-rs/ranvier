// Generated from docs/03_guides/cookbook_http_ingress.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_http_ingress.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn start_job() -> Outcome<String, String> {
    todo!()
}
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;

let trigger_circuit = Axon::simple::<String>("trigger")
    .then(start_job);

Ranvier::http()
    .post("/api/jobs/start", trigger_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
struct CreateOrder {
    product_id: String,
    quantity: u32,
    shipping_address: String,
}

let order_circuit = Axon::typed::<CreateOrder, String>("create-order")
    .then(validate_order)
    .then(persist_order);

Ranvier::http()
    .post_typed::<CreateOrder, _, _>("/api/orders", order_circuit)
    .run(())
    .await?;
#[transition]
async fn validate_order(order: CreateOrder) -> Outcome<CreateOrder, String> {
    todo!()
}
#[transition]
async fn persist_order(order: CreateOrder) -> Outcome<String, String> {
    todo!()
}
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(get_user_post: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use ranvier_core::prelude::*;

let get_user = Axon::simple::<String>("get-user")
    .then_fn("extract-id", |_input, bus| {
        let params = bus.require::<PathParams>();
        let user_id = params.get("id").unwrap_or("unknown");
        Outcome::next(format!("User: {}", user_id))
    });

Ranvier::http()
    .get("/api/users/:id", get_user)
    .get("/api/users/:id/posts/:slug", get_user_post)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) {
// Reading a path parameter as an owned String
let id: Option<String> = bus.get_cloned::<PathParams>().ok()
    .and_then(|params| params.get("id").map(|s| s.to_string()));

// Parsing a path parameter as Uuid
let uuid: Option<uuid::Uuid> = bus.get_cloned::<PathParams>().ok()
    .and_then(|params| params.get("id").and_then(|s| s.parse().ok()));
}
}

// docs/03_guides/cookbook_http_ingress.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(data_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use ranvier_core::bus::Bus;

#[derive(Debug, Clone)]
struct UserAgent(String);

#[derive(Debug, Clone)]
struct AcceptLanguage(String);

Ranvier::http()
    .bus_injector(|parts: &http::request::Parts, bus: &mut Bus| {
        if let Some(ua) = parts.headers.get("user-agent") {
            if let Ok(s) = ua.to_str() {
                bus.insert(UserAgent(s.to_string()));
            }
        }
        if let Some(lang) = parts.headers.get("accept-language") {
            if let Ok(s) = lang.to_str() {
                bus.insert(AcceptLanguage(s.to_string()));
            }
        }
    })
    .get("/api/data", data_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
#[derive(Debug, Clone)]
struct UserAgent(String);
fn _example() {
let circuit = Axon::simple::<String>("data")
    .then_fn("use-context", |_input, bus| {
        let ua = bus.get_cloned::<UserAgent>()
            .map(|u| u.0)
            .unwrap_or_else(|_| "unknown".into());
        Outcome::next(format!("Hello from {}", ua))
    });
}
}

// docs/03_guides/cookbook_http_ingress.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(
    list_products: Axon<(), String, String, ()>,
    get_product: Axon<(), String, String, ()>,
    create_product: Axon<(), String, String, ()>,
    update_product: Axon<(), String, String, ()>,
    delete_product: Axon<(), String, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{guards, prelude::*};
use ranvier_guard::prelude::*;

Ranvier::http()
    // Global: every request gets these
    .guard(RequestIdGuard::<()>::new())
    .guard(AccessLogGuard::<()>::new())
    .guard(CorsGuard::<()>::permissive())
    // Read endpoints: no extra guards
    .get("/api/products", list_products)
    .get("/api/products/:id", get_product)
    // Write endpoints: per-route guards
    .post_with_guards("/api/products", create_product, guards![
        ContentTypeGuard::<()>::json(),
        RequestSizeLimitGuard::<()>::max_2mb(),
    ])
    .put_with_guards("/api/products/:id", update_product, guards![
        ContentTypeGuard::<()>::json(),
    ])
    .delete("/api/products/:id", delete_product)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(data_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;

Ranvier::http()
    .serve_assets(
        "/static",
        StaticAssetSource::directory("./public"),
        StaticAssetPolicy::public_assets(),
    )
    .get("/api/data", data_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .serve_assets(
        "/assets",
        StaticAssetSource::directory("./dist/assets"),
        StaticAssetPolicy::public_assets().immutable_cache(),
    )
    .serve_spa_shell(
        StaticShell::file("./dist/index.html")
            .cache_control("no-store")
            .exclude_prefix("/api")
            .exclude_prefix("/events")
            .exclude_prefix("/ws"),
    )
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
async fn _example(data_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .serve_assets(
        "/assets",
        StaticAssetSource::directory("./build/assets"),
        StaticAssetPolicy::public_assets()
            .immutable_cache()          // hashed filenames get max-age=31536000
            .serve_precompressed()      // check for .br / .gz variants first
            .enable_range_requests(),   // support Range: bytes=X-Y (206 responses)
    )
    .serve_spa_shell(
        StaticShell::file("./build/index.html")
            .cache_control("no-store")
            .exclude_prefix("/api")
            .exclude_prefix("/events")
            .exclude_prefix("/ws"),
    )
    .get("/api/data", data_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
// Still supported, but now treated as a compatibility shim:
Ranvier::http()
    .serve_dir("/assets", "./build/assets")
    .spa_fallback("./build/index.html")
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(data_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;

Ranvier::http()
    .health_endpoint("/health")
    .readiness_liveness("/ready", "/live")
    .health_check("database", |resources| async move {
        // Your health check logic
        Ok::<(), String>(())
    })
    .get("/api/data", data_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .readiness_liveness_default()
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;

Ranvier::http()
    .ws("/ws/chat", |mut conn, _resources, _bus| async move {
        conn.send(WebSocketEvent::text("Welcome!")).await.ok();
        while let Ok(Some(msg)) = conn.next_json::<serde_json::Value>().await {
            let echo = WebSocketEvent::json(&msg).unwrap();
            if conn.send(echo).await.is_err() {
                break;
            }
        }
    })
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(order_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use http::StatusCode;
use ranvier_http::prelude::*;

Ranvier::http()
    .post_with_error("/api/orders", order_circuit, |error: &String| {
        let (status, message) = match error.as_str() {
            e if e.contains("duplicate") => (StatusCode::CONFLICT, "Conflict: duplicate order"),
            e if e.contains("invalid") => (StatusCode::BAD_REQUEST, "Bad Request: invalid input"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error"),
        };
        (status, message).into_response()
    })
    .run(())
    .await?;
Ok(())
}
}
