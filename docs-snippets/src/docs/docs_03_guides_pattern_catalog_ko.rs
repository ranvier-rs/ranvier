// Generated from docs/03_guides/pattern_catalog_ko.md by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/pattern_catalog_ko.md:41: same code as docs/03_guides/pattern_catalog.md:41

// docs/03_guides/pattern_catalog_ko.md:79: same code as docs/03_guides/pattern_catalog.md:79

// docs/03_guides/pattern_catalog_ko.md:119
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
struct In;
struct Out;
type E = String;
#[allow(non_upper_case_globals)]
const output: Out = Out;
fn demo() {
// 실행 전
let mut bus = Bus::new();
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// Transition 내부
#[transition]
async fn run(input: In, _res: &(), bus: &mut Bus) -> Outcome<Out, E> {
    let tenant = bus.get_cloned::<TenantId>();
    let req_id = bus.get_cloned::<RequestId>();
    // ... 컨텍스트 사용
    Outcome::Next(output)
}
}
}

// docs/03_guides/pattern_catalog_ko.md:153
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
fn demo() {
let result: Outcome<(), OrderError> = Outcome::Next(());
#[derive(Debug, Clone, thiserror::Error, Serialize, Deserialize)]
enum OrderError {
    #[error("item not found: {0}")]
    ItemNotFound(String),
    #[error("insufficient stock: need {need}, have {have}")]
    InsufficientStock { need: u32, have: u32 },
    #[error("payment declined: {0}")]
    PaymentDeclined(String),
}

// 특정 에러 변형에 대한 매칭
match result {
    Outcome::Fault(OrderError::PaymentDeclined(reason)) => { /* 재시도 또는 알림 */ }
    Outcome::Fault(OrderError::InsufficientStock { .. }) => { /* 백오더 */ }
    _ => {}
}
}
}

// docs/03_guides/pattern_catalog_ko.md:192: same code as docs/03_guides/pattern_catalog.md:192

// docs/03_guides/pattern_catalog_ko.md:234
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Req;
#[transition]
async fn UnreliableStep(input: Req) -> Outcome<Req, String> {
    Outcome::Next(input)
}
struct InMemoryDlqSink;
impl InMemoryDlqSink {
    fn new() -> Self { InMemoryDlqSink }
}
#[async_trait::async_trait]
impl DlqSink for InMemoryDlqSink {
    async fn store_dead_letter(&self, _: &str, _: &str, _: &str, _: &str, _: &[u8]) -> Result<(), String> { Ok(()) }
}
fn demo(bus: Bus) {
let axon = Axon::<Req, Req, String>::new("resilient")
    .then(UnreliableStep)
    .with_dlq_policy(DlqPolicy::RetryThenDlq {
        max_attempts: 3,
        backoff_ms: 100,
    })
    .with_dlq_sink(InMemoryDlqSink::new());

// 실행 후, 타임라인에서 재시도 이벤트 확인
let timeline = bus.get_cloned::<Timeline>().unwrap();
for event in &timeline.events {
    match event {
        TimelineEvent::NodeRetry { .. } => { /* 기록됨 */ }
        TimelineEvent::DlqExhausted { .. } => { /* 알림 */ }
        _ => {}
    }
}
}
}

// docs/03_guides/pattern_catalog_ko.md:274
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(serde::Serialize, serde::Deserialize)]
struct Order;
async fn demo(axon: Axon<Order, Order, String>, input: Order) -> anyhow::Result<()> {
use ranvier_runtime::{InMemoryPersistenceStore, PersistenceHandle, PersistenceTraceId, PersistenceAutoComplete};

let store = Arc::new(InMemoryPersistenceStore::new());
let handle = PersistenceHandle::from_arc(store.clone() as Arc<dyn PersistenceStore>);

// 영속화와 함께 실행 — 장애 시 트레이스가 열린 상태로 유지
let mut bus = ranvier_core::ranvier_bus!(
    handle.clone(),
    PersistenceTraceId::new("trace-001"),
    PersistenceAutoComplete(false),
);
let result = axon.execute(input, &(), &mut bus).await;

// 장애 시: 마지막 체크포인트에서 재개
let trace = store.load("trace-001").await?.unwrap();
let cursor = store.resume("trace-001", trace.events.last().unwrap().step).await?;
Ok(())
}
}

// docs/03_guides/pattern_catalog_ko.md:310: same code as docs/03_guides/pattern_catalog.md:310

// docs/03_guides/pattern_catalog_ko.md:355
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
use ranvier::prelude::*;
struct In;
struct Out;
type E = String;
struct TenantStore;
impl TenantStore {
    async fn list(&self, tenant: &str) -> Out { todo!() }
}
fn demo() {
use ranvier_core::tenant::TenantId;

// Bus를 통해 테넌트 컨텍스트 주입
let mut bus = Bus::new();
bus.insert(TenantId::new("tenant-a"));

// Transition에서 읽기
#[transition]
async fn run(input: In, store: &TenantStore, bus: &mut Bus) -> Outcome<Out, E> {
    let tenant = match bus.get_cloned::<TenantId>() {
        Ok(tenant) => tenant,
        Err(_) => return Outcome::Fault("missing tenant".to_string()),
    };
    let data = store.list(tenant.as_str()).await;
    Outcome::Next(data)
}
}
}

// docs/03_guides/pattern_catalog_ko.md:398: same code as docs/03_guides/pattern_catalog.md:398

// docs/03_guides/pattern_catalog_ko.md:440: same code as docs/03_guides/pattern_catalog.md:440

// docs/03_guides/pattern_catalog_ko.md:495: same code as docs/03_guides/pattern_catalog.md:495
