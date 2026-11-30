// Generated from docs/03_guides/http_adapter_boundary.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/http_adapter_boundary.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct Claims { sub: String }
fn verify_jwt(token: &str) -> Result<Claims, String> { todo!() }
use ranvier_core::prelude::*;
use ranvier_core::iam::{IamIdentity, IamToken};
use ranvier_macros::transition;

/// Authentication guard — verifies the JWT and injects identity.
#[transition]
async fn authenticate(
    input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<(), String> {
    let token = match bus.get_cloned::<IamToken>() {
        Ok(t) => t.0,
        Err(_) => return Outcome::Fault("Missing Authorization header".into()),
    };

    // verify_jwt(): your JWT library call (application code)
    match verify_jwt(&token) {
        Ok(claims) => {
            let identity = IamIdentity::new(&claims.sub)
                .with_role("user");
            bus.insert(identity);
            Outcome::Next(())
        }
        Err(e) => Outcome::Fault(format!("JWT verification failed: {}", e)),
    }
}
}

// docs/03_guides/http_adapter_boundary.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn fetch_orders_for(subject: &str) -> Vec<String> { todo!() }
#[transition]
async fn list_orders(
    _input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<serde_json::Value, String> {
    let identity = bus.get_cloned::<IamIdentity>()
        .expect("authenticate guard must run first");

    let orders = fetch_orders_for(&identity.subject).await;
    Outcome::Next(serde_json::to_value(orders).unwrap())
}
}

// docs/03_guides/http_adapter_boundary.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Output;
#[transition]
async fn business_logic() -> Outcome<Output, String> {
    todo!()
}
fn build() {
use ranvier_guard::{RateLimitGuard, ClientIdentity};

// 100 requests per 60-second window, per client
let rate_limiter = RateLimitGuard::<()>::new(100, 60_000);

let protected = Axon::<(), (), String>::new("protected-endpoint")
    .then(rate_limiter)
    .then(business_logic);
}
}

// docs/03_guides/http_adapter_boundary.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn build() -> HttpIngress<()> {
Ranvier::http()
    .bus_injector(|parts: &http::request::Parts, bus: &mut Bus| {
        let ip = parts.headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("unknown")
            .to_string();
        bus.insert(ClientIdentity(ip));
    })
    // ... routes
}
}

// docs/03_guides/http_adapter_boundary.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Deserialize)]
struct CreateOrderRequest { items: Vec<String> }
#[transition]
async fn validate_order(
    _input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<(), String> {
    let body = bus.get_cloned::<String>().unwrap_or_default();
    let order: CreateOrderRequest = match serde_json::from_str(&body) {
        Ok(o) => o,
        Err(_) => return Outcome::Fault("Invalid JSON body".into()),
    };

    if order.items.is_empty() {
        return Outcome::Fault("Order must contain at least one item".into());
    }

    bus.insert(order);
    Outcome::Next(())
}
}

// docs/03_guides/http_adapter_boundary.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn orders_circuit() -> Axon<(), String, String> { todo!() }
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("0.0.0.0:3000")
    .request_id_layer()       // ensures x-request-id on request + response
    .get("/orders", orders_circuit())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/http_adapter_boundary.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn slow_circuit() -> Axon<(), String, String> { todo!() }
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use std::time::Duration;

Ranvier::http()
    .bind("0.0.0.0:3000")
    .timeout_layer(Duration::from_secs(30))  // 408 on timeout
    .get("/slow", slow_circuit())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/http_adapter_boundary.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn data_circuit() -> Axon<(), String, String> { todo!() }
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("0.0.0.0:3000")
    .compression_layer()      // gzip for static assets
    .serve_assets(
        "/static",
        StaticAssetSource::directory("./public"),
        StaticAssetPolicy::public_assets().compression(),
    )
    .get("/api/data", data_circuit())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/http_adapter_boundary.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn home_circuit() -> Axon<(), String, String> { todo!() }
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("0.0.0.0:443")
    .tls("certs/server.pem", "certs/server-key.pem")
    .get("/", home_circuit())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/http_adapter_boundary.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn health_circuit() -> Axon<(), String, String> { todo!() }
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("0.0.0.0:3000")
    .serve_assets(
        "/static",
        StaticAssetSource::directory("./public"),
        StaticAssetPolicy::public_assets().compression(),
    )
    .serve_spa_shell(
        StaticShell::file("./public/index.html")
            .cache_control("no-store")
            .exclude_prefix("/api")
            .exclude_prefix("/events")
            .exclude_prefix("/ws"),
    )
    .get("/api/health", health_circuit())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/http_adapter_boundary.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_core::iam::IamToken;
use ranvier_http::Ranvier;
use ranvier_http::prelude::*;
use ranvier_macros::transition;
use ranvier_runtime::Axon;
use ranvier_guard::{
    ClientIdentity, RateLimitGuard,
};
use std::time::Duration;

// ── Guard Transitions (visible in Schematic) ──────────────────

#[transition]
async fn authenticate(
    input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<(), String> {
    let token = match bus.get_cloned::<IamToken>() {
        Ok(t) => t.0,
        Err(_) => return Outcome::Fault("Unauthorized".into()),
    };
    // ... verify token, insert IamIdentity into bus ...
    Outcome::Next(())
}

#[transition]
async fn create_order(
    _input: (),
    _res: &(),
    bus: &mut Bus,
) -> Outcome<serde_json::Value, String> {
    let body = bus.get_cloned::<String>().unwrap_or_default();
    // ... validate, persist, return ...
    Outcome::Next(serde_json::json!({ "id": 1, "status": "created" }))
}

fn order_circuit() -> Axon<(), serde_json::Value, String> {
    Axon::<(), (), String>::new("create-order")
        .then(authenticate)                        // guard: auth
        .then(RateLimitGuard::<()>::new(50, 60_000)) // guard: rate limit
        .then(create_order)                        // business logic
}

// ── HTTP Adapter (protocol plumbing) ──────────────────────────

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    Ranvier::http()
        .bind("0.0.0.0:3000")
        // Adapter-level concerns:
        .request_id_layer()
        .timeout_layer(Duration::from_secs(30))
        // Bus injection bridges adapter → circuit:
        .bus_injector(|parts, bus| {
            // Inject bearer token for guard transitions
            if let Some(auth) = parts.headers.get("authorization") {
                if let Ok(val) = auth.to_str() {
                    if let Some(token) = val.strip_prefix("Bearer ") {
                        bus.insert(IamToken(token.to_string()));
                    }
                }
            }
            // Inject client IP for rate limiting
            let ip = parts.headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("unknown")
                .to_string();
            bus.insert(ClientIdentity(ip));
        })
        // Route wiring (circuits contain guard + business transitions):
        .post("/orders", order_circuit())
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
