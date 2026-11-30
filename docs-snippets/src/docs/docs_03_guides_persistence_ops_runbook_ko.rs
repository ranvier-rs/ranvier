// Generated from docs/03_guides/persistence_ops_runbook_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/persistence_ops_runbook_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::env;
async fn startup() -> anyhow::Result<()> {
let pool = sqlx::PgPool::connect(&env::var("DATABASE_URL")?).await?;
let store = PostgresPersistenceStore::new(pool.clone());
store.ensure_schema().await?;   // 멱등성 — 시작 시 한 번 호출
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::env;
async fn startup() -> anyhow::Result<()> {
let store = RedisPersistenceStore::connect(&env::var("REDIS_URL")?).await?;
store.ensure_schema().await?;   // 저장소 형식 확인 — 시작 시 한 번 호출
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn inspect(store: &dyn PersistenceStore, trace_id: &str) -> anyhow::Result<()> {
let trace = store.load(trace_id).await?.expect("trace exists");
match trace.reconciliation() {
    TraceReconciliation::PendingIntent { step, node_id, .. } => { /* 효과 확인 */ }
    other => { /* 표 참고 */ }
}
Ok(())
}
}

// docs/03_guides/persistence_ops_runbook_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn now_ms() -> u64 { todo!() }
// now_ms()는 애플리케이션의 시계 헬퍼입니다 (Unix epoch 밀리초).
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

// docs/03_guides/persistence_ops_runbook_ko.md block 05: same code as docs/03_guides/persistence_ops_runbook.md block 05

// docs/03_guides/persistence_ops_runbook_ko.md block 06: same code as docs/03_guides/persistence_ops_runbook.md block 06

// docs/03_guides/persistence_ops_runbook_ko.md block 07: same code as docs/03_guides/persistence_ops_runbook.md block 07

// docs/03_guides/persistence_ops_runbook_ko.md block 08: same code as docs/03_guides/persistence_ops_runbook.md block 08

// docs/03_guides/persistence_ops_runbook_ko.md block 09: same code as docs/03_guides/persistence_ops_runbook.md block 09

// docs/03_guides/persistence_ops_runbook_ko.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use std::time::Duration;
async fn connect(database_url: String) -> anyhow::Result<()> {
let pool = sqlx::postgres::PgPoolOptions::new()
    .max_connections(20)     // DB max_connections / 예상 동시성에 맞춤
    .min_connections(5)      // 웜 커넥션 유지
    .acquire_timeout(Duration::from_secs(3))
    .connect(&database_url).await?;
Ok(())
}
}
