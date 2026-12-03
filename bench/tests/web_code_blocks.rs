// Generated from public web strings by web/scripts/extract-code-blocks-fixture.mjs. Do not edit.
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_pipeline {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ValidateInput;
#[async_trait::async_trait]
impl Transition<(), String> for ValidateInput {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(String::new())
    }
}
#[derive(Clone)]
struct ProcessData;
#[async_trait::async_trait]
impl Transition<String, String> for ProcessData {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
#[derive(Clone)]
struct FormatOutput;
#[async_trait::async_trait]
impl Transition<String, String> for FormatOutput {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
fn build() {
let axon = Axon::simple::<String>("pipeline")
    .then(ValidateInput)
    .then(ProcessData)
    .then(FormatOutput);
let _ = axon;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_tenant_en {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
fn build(bus: &mut Bus) {
bus.insert(TenantId::new("tenant-a"));
// Inside transition:
let tenant = bus.read::<TenantId>();
let _ = tenant;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod getting_started_tenant_ko {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
fn build(bus: &mut Bus) {
bus.insert(TenantId::new("tenant-a"));
// 트랜지션 내부에서:
let tenant = bus.read::<TenantId>();
let _ = tenant;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod dlq_policy {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
fn build(axon: Axon<String, String, String>) {
axon.with_dlq_policy(DlqPolicy::RetryThenDlq {
    max_attempts: 3,
    backoff_ms: 100,
});
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_resources {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
use async_trait::async_trait;
#[derive(Clone)]
struct FetchUser;
struct UserId;
struct User;
struct DbPool;
impl DbPool {
    async fn query_user(&self, _id: &UserId) -> User { User }
}
#[async_trait]
impl Transition<UserId, User> for FetchUser {
    type Error = String;
    type Resources = DbPool;

    async fn run(&self, id: UserId, pool: &DbPool, _bus: &mut Bus)
        -> Outcome<User, String> {
        Outcome::Next(pool.query_user(&id).await)
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_bus_en {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug)]
struct RequestId(String);
fn build(bus: &mut Bus) {
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// Inside transition
let tenant = bus.read::<TenantId>();
let req_id = bus.read::<RequestId>();
let _ = (tenant, req_id);
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_bus_ko {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug)]
struct RequestId(String);
fn build(bus: &mut Bus) {
bus.insert(RequestId("req-abc".into()));
bus.insert(TenantId::new("tenant-1"));

// 트랜지션 내부에서
let tenant = bus.read::<TenantId>();
let req_id = bus.read::<RequestId>();
let _ = (tenant, req_id);
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_dlq_sink {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
struct Sink;
#[async_trait::async_trait]
impl DlqSink for Sink {
    async fn store_dead_letter(&self, _: &str, _: &str, _: &str, _: &str, _: &[u8]) -> Result<(), String> { Ok(()) }
}
fn build(axon: Axon<String, String, String>, dlq_sink: Sink) {
let _ = {
axon.with_dlq_policy(DlqPolicy::RetryThenDlq {
    max_attempts: 3,
    backoff_ms: 100,
})
.with_dlq_sink(dlq_sink);
};
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_compensation_en {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::prelude::*;
use async_trait::async_trait;
struct RefundPayment;
#[async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext)
        -> anyhow::Result<()> {
        println!("Refunding trace={}", ctx.trace_id);
        Ok(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_compensation_ko {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
use ranvier_runtime::prelude::*;
use async_trait::async_trait;
struct RefundPayment;
#[async_trait]
impl CompensationHook for RefundPayment {
    async fn compensate(&self, ctx: CompensationContext)
        -> anyhow::Result<()> {
        println!("환불 처리 trace={}", ctx.trace_id);
        Ok(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_tenant_isolation {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
struct Store;
impl Store {
    async fn list(&self, _tenant: &str) -> Vec<String> { Vec::new() }
}
async fn step(bus: &mut Bus, store: &Store) -> Outcome<Vec<String>, String> {
bus.insert(TenantId::new("tenant-a"));

// Inside transition
let Some(tenant) = bus.read::<TenantId>() else {
    return Outcome::Fault("missing tenant".to_string());
};
let data = store.list(tenant.as_str()).await;
Outcome::Next(data)
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_circuit_breaker {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};
struct Breaker {
    failure_count: AtomicU64,
    threshold: u64,
}
impl Breaker {
    fn check(&self) -> Outcome<(), String> {
let failures = self.failure_count.load(Ordering::SeqCst);
if failures >= self.threshold {
    return Outcome::Fault("circuit open".to_string());
}
Outcome::Next(())
    }
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod pattern_timeout {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;
use std::time::Duration;
use tokio::time::timeout;
async fn slow_op(input: &String) -> Result<String, std::io::Error> { Ok(input.clone()) }
async fn step(input: String) -> Outcome<String, String> {
match timeout(Duration::from_millis(500), slow_op(&input)).await {
    Ok(Ok(result)) => Outcome::Next(result),
    Ok(Err(e)) => Outcome::Fault(e.to_string()),
    Err(_) => Outcome::Fault("timed out".to_string()),
}
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod tutorial {
#![allow(dead_code, unused_variables, unused_imports, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn greet() -> Outcome<String, String> {
    Outcome::Next("Hello, Ranvier!".to_string())
}

#[transition]
async fn exclaim(state: String) -> Outcome<String, String> {
    Outcome::Next(format!("{} 🚀", state))
}
mod run {
use super::*;
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let hello = Axon::simple::<String>("HelloWorld")
        .then(greet)
        .then(exclaim);

    if hello.maybe_export_and_exit()? {
        return Ok(());
    }

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .route("/", hello)
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}
}
