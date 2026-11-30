// Generated from docs/03_guides/pattern_catalog.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/pattern_catalog.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Input;
macro_rules! step {
    ($($name:ident),*) => {$(
        #[derive(Clone)]
        struct $name;
        #[async_trait::async_trait]
        impl Transition<Input, Input> for $name {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Input, String> {
                Outcome::Next(input)
            }
        }
    )*};
}
step!(ValidateInput, ProcessData, FormatOutput);
async fn demo(input: Input) {
let axon = Axon::<Input, Input, String>::new("pipeline")
    .then(ValidateInput)
    .then(ProcessData)
    .then(FormatOutput);

let mut bus = Bus::new();
let result = axon.execute(input, &(), &mut bus).await;
}
}

// docs/03_guides/pattern_catalog.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct UserId;
#[derive(serde::Serialize, serde::Deserialize)]
struct User;
async fn demo(input: UserId, mut bus: Bus) {
#[derive(Clone)]
struct FetchUser;
impl DbPool {
    fn new() -> Self { todo!() }
    async fn query_user(&self, id: &UserId) -> User { todo!() }
}
let axon = Axon::<UserId, UserId, String, DbPool>::new("fetch-user").then(FetchUser);
#[derive(Clone)]
struct DbPool { /* ... */ }

#[async_trait]
impl Transition<UserId, User> for FetchUser {
    type Error = String;
    type Resources = DbPool;

    async fn run(&self, id: UserId, pool: &DbPool, _bus: &mut Bus) -> Outcome<User, String> {
        let user = pool.query_user(&id).await;
        Outcome::Next(user)
    }
}

let pool = DbPool::new();
let result = axon.execute(input, &pool, &mut bus).await;
}
}

// docs/03_guides/pattern_catalog.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct In;
struct Out;
type E = String;
#[allow(non_upper_case_globals)]
const output: Out = Out;
fn demo() {
// Before execution
let mut bus = Bus::new();
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// Inside transition
#[transition]
async fn run(input: In, _res: &(), bus: &mut Bus) -> Outcome<Out, E> {
    let tenant = bus.get_cloned::<TenantId>();
    let req_id = bus.get_cloned::<RequestId>();
    // ... use context
    Outcome::Next(output)
}
}
}

// docs/03_guides/pattern_catalog.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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

// Match on specific error variants
match result {
    Outcome::Fault(OrderError::PaymentDeclined(reason)) => { /* retry or notify */ }
    Outcome::Fault(OrderError::InsufficientStock { .. }) => { /* backorder */ }
    _ => {}
}
}
}

// docs/03_guides/pattern_catalog.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize)]
struct Order { total: u64 }
type E = String;
struct Step;
impl Step {
async fn run(&self, order: Order, _res: &(), _bus: &mut Bus) -> Outcome<Order, E> {
    if order.total > 10_000 {
        return Outcome::Branch(
            "high_value".into(),
            Some(serde_json::to_value(&order).unwrap()),
        );
    }
    Outcome::Next(order)
}
}
}

// docs/03_guides/pattern_catalog.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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
    // InMemoryDlqSink: your DlqSink implementation (see examples/retry-dlq-demo)
    .with_dlq_sink(InMemoryDlqSink::new());

// After execution, check timeline for retry events
let timeline = bus.get_cloned::<Timeline>().unwrap();
for event in &timeline.events {
    match event {
        TimelineEvent::NodeRetry { .. } => { /* logged */ }
        TimelineEvent::DlqExhausted { .. } => { /* alert */ }
        _ => {}
    }
}
}
}

// docs/03_guides/pattern_catalog.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(serde::Serialize, serde::Deserialize)]
struct Order;
async fn demo(axon: Axon<Order, Order, String>, input: Order) -> anyhow::Result<()> {
use ranvier_runtime::{InMemoryPersistenceStore, PersistenceHandle, PersistenceTraceId, PersistenceAutoComplete};

let store = Arc::new(InMemoryPersistenceStore::new());
let handle = PersistenceHandle::from_arc(store.clone() as Arc<dyn PersistenceStore>);

// Execute with persistence — trace stays open on fault
let mut bus = ranvier_core::ranvier_bus!(
    handle.clone(),
    PersistenceTraceId::new("trace-001"),
    PersistenceAutoComplete(false),
);
let result = axon.execute(input, &(), &mut bus).await;

// On fault: resume from last checkpoint
let trace = store.load("trace-001").await?.unwrap();
let cursor = store.resume("trace-001", trace.events.last().unwrap().step).await?;
Ok(())
}
}

// docs/03_guides/pattern_catalog.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
fn demo(handle: PersistenceHandle) {
use ranvier_runtime::{CompensationHook, CompensationContext, CompensationHandle, CompensationRetryPolicy};

#[derive(Clone)]
struct RefundPayment;

#[async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext) -> anyhow::Result<()> {
        println!("Refunding trace={} at step={}", ctx.trace_id, ctx.fault_step);
        Ok(())
    }
}

let mut bus = ranvier_core::ranvier_bus!(
    handle,
    PersistenceTraceId::new("order-123"),
    CompensationHandle::from_hook(RefundPayment),
    CompensationRetryPolicy { max_attempts: 2, backoff_ms: 100 },
);
}
}

// docs/03_guides/pattern_catalog.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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

// Inject tenant context via Bus
let mut bus = Bus::new();
bus.insert(TenantId::new("tenant-a"));

// Read in transition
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

// docs/03_guides/pattern_catalog.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct OrderRequest { amount: i64, item: String }
#[transition]
async fn ValidateOrder(input: OrderRequest) -> Outcome<OrderRequest, String> {
    if input.amount < 0 { Outcome::Fault("negative amount".into()) } else { Outcome::Next(input) }
}
#[transition]
async fn ProcessOrder(input: OrderRequest) -> Outcome<OrderRequest, String> {
    Outcome::Next(input)
}
fn valid_input() -> OrderRequest { OrderRequest { amount: 1, item: "Widget".into() } }
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_validate_rejects_negative() {
    let t = ValidateOrder;
    let mut bus = Bus::new();

    let input = OrderRequest { amount: -1, item: "Widget".into() };
    let result = t.run(input, &(), &mut bus).await;

    assert!(result.is_fault());
}

#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_full_pipeline() {
    let axon = Axon::<OrderRequest, OrderRequest, String>::new("test")
        .then(ValidateOrder)
        .then(ProcessOrder);

    let mut bus = Bus::new();
    let result = axon.execute(valid_input(), &(), &mut bus).await;
    assert!(matches!(result, ExecutionReport::Unpersisted { result: Outcome::Next(_), .. }));
}
}

// docs/03_guides/pattern_catalog.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
use std::sync::Arc;
struct Request;
struct Response;
async fn external_call(req: &Request) -> Result<Response, String> { todo!() }
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone)]
enum CircuitState { Closed, Open }

#[derive(Clone)]
struct CircuitBreakerGateway {
    failure_count: Arc<AtomicU32>,
    threshold: u32,
}

#[async_trait]
impl Transition<Request, Response> for CircuitBreakerGateway {
    type Error = String;
    type Resources = ();

    async fn run(&self, req: Request, _: &(), _: &mut Bus) -> Outcome<Response, String> {
        let failures = self.failure_count.load(Ordering::SeqCst);
        if failures >= self.threshold {
            return Outcome::Fault("circuit open".to_string());
        }
        match external_call(&req).await {
            Ok(res) => {
                self.failure_count.store(0, Ordering::SeqCst);
                Outcome::Next(res)
            }
            Err(e) => {
                self.failure_count.fetch_add(1, Ordering::SeqCst);
                Outcome::Fault(e.to_string())
            }
        }
    }
}
}

// docs/03_guides/pattern_catalog.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
struct Input;
struct Output;
#[derive(Clone)]
struct TimedStep;
async fn slow_operation(input: &Input) -> Result<Output, String> { todo!() }
use tokio::time::{timeout, Duration};

#[async_trait]
impl Transition<Input, Output> for TimedStep {
    type Error = String;
    type Resources = ();

    async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Output, String> {
        match timeout(Duration::from_millis(500), slow_operation(&input)).await {
            Ok(Ok(result)) => Outcome::Next(result),
            Ok(Err(e)) => Outcome::Fault(e.to_string()),
            Err(_) => Outcome::Fault("operation timed out".to_string()),
        }
    }
}
}
