// Generated from docs/manual/04_PERSISTENCE.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/04_PERSISTENCE.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
fn _example(bus: &mut Bus) {
use ranvier_runtime::persistence::*;

let store = InMemoryPersistenceStore::new();
let handle = PersistenceHandle::from_store(store);
bus.insert(handle);
}
}

// docs/manual/04_PERSISTENCE.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::*;
async fn _example(bus: &mut Bus, database_url: String) -> anyhow::Result<()> {
// Cargo.toml: ranvier-runtime = { features = ["persistence-postgres"] }

let pool = sqlx::PgPool::connect(&database_url).await?;
let store = PostgresPersistenceStore::new(pool);
store.ensure_schema().await?;   // create tables if absent (idempotent)

let handle = PersistenceHandle::from_store(store);
bus.insert(handle);
Ok(())
}
}

// docs/manual/04_PERSISTENCE.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::*;
async fn _example(bus: &mut Bus, redis_url: String) -> anyhow::Result<()> {
// Cargo.toml: ranvier-runtime = { features = ["persistence-redis"] }

let store = RedisPersistenceStore::connect(&redis_url).await?;
let handle = PersistenceHandle::from_store(store);
bus.insert(handle);
Ok(())
}
}

// docs/manual/04_PERSISTENCE.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> anyhow::Result<()> {
use ranvier_runtime::persistence::*;
use std::time::{SystemTime, UNIX_EPOCH};

let store = InMemoryPersistenceStore::new();
let trace_id = "order-trace-001".to_string();

// Checkpoint step 0
store.append(PersistenceEnvelope {
    trace_id: trace_id.clone(),
    circuit: "order-pipeline".to_string(),
    schematic_version: "1.0.0".to_string(),
    event_sequence: 0,
    event_type: PersistenceEventType::Result,
    step: 0,
    node_id: None,
    outcome_kind: "Next".to_string(),
    timestamp_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
    payload_hash: None,
    payload: None,
}).await?;

// Mark complete
store.complete(&trace_id, CompletionState::Success).await?;
Ok(())
}
}

// docs/manual/04_PERSISTENCE.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::*;
async fn _example(store: InMemoryPersistenceStore, trace_id: String) -> anyhow::Result<()> {
let persisted = store.load(&trace_id).await?;

if let Some(trace) = persisted {
    if trace.completion.is_none() {
        let last_step = trace.events.last().map(|e| e.step).unwrap_or(0);
        let cursor = store.resume(&trace_id, last_step).await?;
        tracing::info!(
            trace_id = %trace_id,
            next_step = cursor.next_step,
            "workflow resumed"
        );
    }
}
Ok(())
}
}

// docs/manual/04_PERSISTENCE.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct PaymentClient;
impl PaymentClient {
    async fn refund(&self, _trace_id: &str) -> anyhow::Result<()> {
        Ok(())
    }
}
use ranvier_runtime::persistence::*;

struct RefundPayment {
    payment_client: PaymentClient,
}

#[async_trait::async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext) -> anyhow::Result<()> {
        tracing::warn!(
            trace_id = %ctx.trace_id,
            fault_step = ctx.fault_step,
            "compensating payment"
        );
        self.payment_client.refund(&ctx.trace_id).await?;
        Ok(())
    }
}
}

// docs/manual/04_PERSISTENCE.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::*;
struct PaymentClient;
struct RefundPayment {
    payment_client: PaymentClient,
}
#[async_trait::async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, _ctx: CompensationContext) -> anyhow::Result<()> {
        Ok(())
    }
}
fn _example(bus: &mut Bus, payment_client: PaymentClient) {
let hook = RefundPayment { payment_client };
let handle = CompensationHandle::from_hook(hook);
bus.insert(handle);
}
}

// docs/manual/04_PERSISTENCE.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::*;
fn _example(bus: &mut Bus) {
let idempotency = InMemoryCompensationIdempotencyStore::new();
let idempotency_handle = CompensationIdempotencyHandle::from_store(idempotency);
bus.insert(idempotency_handle);
}
}

// docs/manual/04_PERSISTENCE.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::persistence::*;
fn _example() {
// No external dependencies — use InMemory
let store = InMemoryPersistenceStore::new();
}
}

// docs/manual/04_PERSISTENCE.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::persistence::*;
use std::env;
async fn _example() -> anyhow::Result<()> {
let pool = sqlx::PgPool::connect(&env::var("DATABASE_URL")?).await?;
let store = PostgresPersistenceStore::new(pool);
store.ensure_schema().await?;
Ok(())
}
}

// docs/manual/04_PERSISTENCE.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::persistence::*;
use std::time::Duration;
async fn _example(database_url: String) -> anyhow::Result<()> {
let pool = sqlx::postgres::PgPoolOptions::new()
    .max_connections(20)
    .min_connections(5)
    .acquire_timeout(Duration::from_secs(3))
    .connect(&database_url).await?;
let store = PostgresPersistenceStore::new(pool);
store.ensure_schema().await?;
Ok(())
}
}
