// Generated from docs/03_guides/persistence_ops_runbook.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/persistence_ops_runbook.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::env;
async fn startup() -> anyhow::Result<()> {
let pool = sqlx::PgPool::connect(&env::var("DATABASE_URL")?).await?;
let store = PostgresPersistenceStore::new(pool.clone());
store.ensure_schema().await?;   // idempotent -- call once at startup
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::env;
async fn startup() -> anyhow::Result<()> {
let store = RedisPersistenceStore::connect(&env::var("REDIS_URL")?).await?;
store.ensure_schema().await?;   // checks the store format -- call once at startup
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn inspect(store: &dyn PersistenceStore, trace_id: &str) -> anyhow::Result<()> {
let trace = store.load(trace_id).await?.expect("trace exists");
match trace.reconciliation() {
    TraceReconciliation::PendingIntent { step, node_id, .. } => { /* check the effect */ }
    other => { /* see the table */ }
}
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn now_ms() -> u64 { todo!() }
// now_ms() is your application's clock helper (Unix epoch milliseconds).
fn operator_event(
    trace: &PersistedTrace,
    event_type: PersistenceEventType,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> PersistenceEnvelope {
    let first = &trace.events[0];
    PersistenceEnvelope {
        trace_id: trace.trace_id.clone(),
        circuit: first.circuit.clone(),
        schematic_version: first.schematic_version.clone(),
        event_sequence: trace.events.len() as u64,
        event_type,
        step,
        node_id,
        outcome_kind: outcome_kind.to_string(),
        timestamp_ms: now_ms(),
        payload_hash: None,
        payload,
    }
}
}

// docs/03_guides/persistence_ops_runbook.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::persistence::Intervention;
#[derive(serde::Serialize)]
struct Charged;
#[derive(serde::Serialize)]
struct MyError;
fn now_ms() -> u64 { todo!() }
fn operator_event(
    trace: &PersistedTrace,
    event_type: PersistenceEventType,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> PersistenceEnvelope { todo!() }
async fn repair(
    store: &dyn PersistenceStore,
    axon: Axon<(), (), String>,
    trace: PersistedTrace,
    trace_id: &str,
    step: u64,
    node_id: Option<String>,
    charged: Charged,
    reason: MyError,
    node_input: serde_json::Value,
    fault: serde_json::Value,
    fault_payload: Option<serde_json::Value>,
) -> anyhow::Result<()> {
let result = serde_json::to_value(Outcome::<Charged, MyError>::Next(charged))?;
store.append(operator_event(&trace, PersistenceEventType::Result, step,
    node_id.clone(), "Next", Some(result))).await?;
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::persistence::Intervention;
#[derive(serde::Serialize)]
struct Charged;
#[derive(serde::Serialize)]
struct MyError;
fn now_ms() -> u64 { todo!() }
fn operator_event(
    trace: &PersistedTrace,
    event_type: PersistenceEventType,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> PersistenceEnvelope { todo!() }
async fn repair(
    store: &dyn PersistenceStore,
    axon: Axon<(), (), String>,
    trace: PersistedTrace,
    trace_id: &str,
    step: u64,
    node_id: Option<String>,
    charged: Charged,
    reason: MyError,
    node_input: serde_json::Value,
    fault: serde_json::Value,
    fault_payload: Option<serde_json::Value>,
) -> anyhow::Result<()> {
let closed = serde_json::to_value(Outcome::<Charged, MyError>::Fault(reason))?;
store.append(operator_event(&trace, PersistenceEventType::Result, step,
    node_id.clone(), "Fault", Some(closed))).await?;
let trace = store.load(trace_id).await?.expect("trace exists");
store.save_intervention(trace_id, Intervention {
    target_node: axon.schematic.nodes[step as usize].label.clone(),
    payload_override: Some(node_input),
    timestamp_ms: now_ms(),
    expected_event_sequence: trace.events.len() as u64,
    operator: None,
}).await?;
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::persistence::Intervention;
#[derive(serde::Serialize)]
struct Charged;
#[derive(serde::Serialize)]
struct MyError;
fn now_ms() -> u64 { todo!() }
fn operator_event(
    trace: &PersistedTrace,
    event_type: PersistenceEventType,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> PersistenceEnvelope { todo!() }
async fn repair(
    store: &dyn PersistenceStore,
    axon: Axon<(), (), String>,
    trace: PersistedTrace,
    trace_id: &str,
    step: u64,
    node_id: Option<String>,
    charged: Charged,
    reason: MyError,
    node_input: serde_json::Value,
    fault: serde_json::Value,
    fault_payload: Option<serde_json::Value>,
) -> anyhow::Result<()> {
store.append(operator_event(&trace, PersistenceEventType::Result, step,
    node_id, "Fault", Some(fault.clone()))).await?;
let trace = store.load(trace_id).await?.expect("trace exists");
store.append(operator_event(&trace, PersistenceEventType::Terminal, step + 1,
    None, "Fault", Some(fault))).await?;
store.complete(trace_id, CompletionState::Fault).await?;
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::persistence::Intervention;
#[derive(serde::Serialize)]
struct Charged;
#[derive(serde::Serialize)]
struct MyError;
fn now_ms() -> u64 { todo!() }
fn operator_event(
    trace: &PersistedTrace,
    event_type: PersistenceEventType,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> PersistenceEnvelope { todo!() }
async fn repair(
    store: &dyn PersistenceStore,
    axon: Axon<(), (), String>,
    trace: PersistedTrace,
    trace_id: &str,
    step: u64,
    node_id: Option<String>,
    charged: Charged,
    reason: MyError,
    node_input: serde_json::Value,
    fault: serde_json::Value,
    fault_payload: Option<serde_json::Value>,
) -> anyhow::Result<()> {
store.append(operator_event(&trace, PersistenceEventType::Compensation, step,
    Some("external-compensation".into()), "Compensated",
    Some(serde_json::json!({"outcome": "completed"})))).await?;
let trace = store.load(trace_id).await?.expect("trace exists");
store.append(operator_event(&trace, PersistenceEventType::Terminal, step + 1,
    None, "Fault", fault_payload)).await?;
store.complete(trace_id, CompletionState::Compensated).await?;
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::core::timestamp::{now, unix_millis, Duration};
use ranvier::prelude::*;
async fn cleanup(idempotency_store: PostgresCompensationIdempotencyStore) -> anyhow::Result<()> {
let cutoff_ms = unix_millis(now() - Duration::days(30));
let purged = idempotency_store.purge_older_than_ms(cutoff_ms).await?;
tracing::info!(purged_rows = purged, "idempotency cleanup complete");
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::time::Duration;
async fn connect(database_url: String) -> anyhow::Result<()> {
let pool = sqlx::postgres::PgPoolOptions::new()
    .max_connections(20)     // match your DB max_connections / expected concurrency
    .min_connections(5)      // keep warm connections ready
    .acquire_timeout(Duration::from_secs(3))
    .connect(&database_url).await?;
Ok(())
}
}
