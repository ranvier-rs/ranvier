// Generated from docs/manual/ranvier/operations.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/ranvier/operations.md block 01: same code as docs/manual/ranvier/operations.ko.md block 01

// docs/manual/ranvier/operations.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .on_start(|| println!("Server started"))
    .on_shutdown(|| println!("Shutdown complete"))
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.md block 03: same code as docs/manual/ranvier/operations.ko.md block 03

// docs/manual/ranvier/operations.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn check_database_connection() -> Result<(), String> {
    Ok(())
}
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .health_endpoint("/health")
    .health_check("database", |_resources| async {
        // Return Ok(()) or Err(String)
        check_database_connection().await
    })
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .health_endpoint("/health")
    .readiness_liveness_default()   // adds /ready and /live
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.md block 06: same code as docs/manual/ranvier/operations.ko.md block 06

// docs/manual/ranvier/operations.md block 07: same code as docs/manual/ranvier/operations.ko.md block 07

// docs/manual/ranvier/operations.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
type T = String;
struct LogRequestId;
#[async_trait::async_trait]
impl Transition<T, T> for LogRequestId {
    type Error = String;
    type Resources = ();
async fn run(&self, input: T, _res: &(), bus: &mut Bus) -> Outcome<T, String> {
    // Every route has it: the x-request-id header, or a new UUID when no layer set one.
    if let Ok(RequestId(request_id)) = bus.get_cloned::<RequestId>() {
        tracing::info!(%request_id, "Processing request");
    }
    Outcome::next(input)
}
}
}

// docs/manual/ranvier/operations.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let config = RanvierConfig::load()?;
config.init_logging();

Ranvier::http()
    .config(&config)   // applies bind address, shutdown timeout, telemetry
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let config = RanvierConfig::load()?;
config.init_logging();
// or standalone:
ranvier_core::config::init_logging(&config.logging);
Ok(())
}
}

// docs/manual/ranvier/operations.md block 11: same code as docs/manual/ranvier/operations.ko.md block 11

// docs/manual/ranvier/operations.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
async fn _example(schematic: Schematic) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_inspector::trace_store::InMemoryTraceStore;

let store = InMemoryTraceStore::new(1000);  // retain last 1000 traces
Inspector::new(schematic, 3001)
    .with_trace_store(Arc::new(store))
    .serve()
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_macros::transition;
#[transition]
async fn business_logic() -> ranvier_core::Outcome<String, String> {
    ranvier_core::Outcome::Next("ok".to_string())
}
use ranvier::prelude::*;
use ranvier_core::config::RanvierConfig;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // Load layered config (file + profile + env)
    let config = RanvierConfig::load()?;
    config.init_logging();

    // Build the circuit
    let api = Axon::simple::<String>("api")
        .then(business_logic);

    // Launch with full operational stack
    Ranvier::http()
        .config(&config)                    // bind + shutdown + telemetry
        .health_endpoint("/health")         // basic health
        .readiness_liveness_default()       // /ready + /live
        .get("/api", api)
        .layer(PropagateRequestIdLayer::x_request_id())
        // access log (the default level is DEBUG)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .on_start(|| println!("Ranvier is ready"))
        .on_shutdown(|| println!("Shutdown complete"))
        .run(())
        .await?;

    Ok(())
}
}
