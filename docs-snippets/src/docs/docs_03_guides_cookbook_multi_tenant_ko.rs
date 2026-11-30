// Generated from docs/03_guides/cookbook_multi_tenant_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_multi_tenant_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
/// Bus 타입: TenantGuard가 추출한 테넌트 식별자.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TenantContext {
    pub tenant_id: String,
    pub plan: TenantPlan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TenantPlan {
    Free,
    Pro,
    Enterprise,
}

impl TenantContext {
    pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            plan,
        }
    }
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
use async_trait::async_trait;
use ranvier_core::prelude::*;

#[derive(Debug, Clone)]
pub struct TenantGuard<T> {
    _marker: std::marker::PhantomData<T>,
}

impl<T> TenantGuard<T> {
    pub fn new() -> Self {
        Self { _marker: std::marker::PhantomData }
    }
}

#[async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantGuard<T> {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        // bus_injector가 주입한 원시 헤더를 읽는다
        let headers = bus.get_cloned::<Vec<(String, String)>>();

        let tenant_id = headers.ok()
            .and_then(|h| {
                h.iter()
                    .find(|(k, _)| k == "x-tenant-id")
                    .map(|(_, v)| v.clone())
            });

        match tenant_id {
            Some(id) if !id.is_empty() => {
                // 테넌트 플랜 조회 (프로덕션에서는 DB/캐시 조회)
                let plan = resolve_plan(&id);
                bus.insert(TenantContext::new(id, plan));
                Outcome::next(input)
            }
            _ => Outcome::fault("401 Unauthorized: missing X-Tenant-Id header".into()),
        }
    }
}

fn resolve_plan(tenant_id: &str) -> TenantPlan {
    // 스텁 — 실제로는 DB/캐시 조회로 대체
    match tenant_id {
        id if id.starts_with("ent-") => TenantPlan::Enterprise,
        id if id.starts_with("pro-") => TenantPlan::Pro,
        _ => TenantPlan::Free,
    }
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
fn _example(bus: &mut Bus) {
// TenantGuard::run() 내부에서
let identity = bus.get_cloned::<ranvier_core::iam::IamIdentity>();
let tenant_id = identity.ok()
    .and_then(|id| id.claims.get("tenant_id").and_then(|v| v.as_str()).map(String::from));
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
fn _example(headers: Result<Vec<(String, String)>, BusAccessError>) {
// TenantGuard::run() 내부에서
let host = headers.ok()
    .and_then(|h| h.iter().find(|(k, _)| k == "host").map(|(_, v)| v.clone()));
let tenant_id = host
    .and_then(|h| h.split('.').next().map(String::from))
    .filter(|sub| sub != "www" && sub != "api");
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
fn _example(parts: &http::request::Parts, bus: &mut Bus) {
// bus_injector에서 PathParams로 추출
use ranvier_http::PathParams;

if let Some(params) = parts.extensions.get::<PathParams>() {
    if let Some(tid) = params.get("tenant_id") {
        bus.insert(TenantContext::new(tid, TenantPlan::Free));
    }
}

// 라우트: /api/:tenant_id/orders
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
fn _example() {
use ranvier_core::prelude::*;
use ranvier_macros::transition;
use ranvier_runtime::Axon;

#[transition]
async fn validate_order(order: CreateOrder, bus: &mut Bus) -> Outcome<CreateOrder, String> {
    let tenant = bus.require::<TenantContext>();
    tracing::info!(tenant_id = %tenant.tenant_id, "주문 검증 중");

    if order.quantity == 0 {
        return Outcome::fault("수량은 0보다 커야 합니다".into());
    }
    Outcome::next(order)
}

#[transition]
async fn persist_order(order: CreateOrder, bus: &mut Bus) -> Outcome<String, String> {
    let tenant = bus.require::<TenantContext>().clone();
    let pool = bus.require::<DbPool>().0.clone();

    try_outcome!(
        sqlx::query("INSERT INTO orders (tenant_id, product_id, quantity) VALUES ($1, $2, $3)")
            .bind(&tenant.tenant_id)
            .bind(&order.product_id)
            .bind(order.quantity)
            .execute(&pool)
            .await
    );

    Outcome::next(format!("tenant {}의 주문이 생성됨", tenant.tenant_id))
}

let order_pipeline = Axon::typed::<CreateOrder, String>("create-order")
    .then(validate_order)
    .then(persist_order);
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 07: same code as docs/03_guides/cookbook_multi_tenant.md block 07

// docs/03_guides/cookbook_multi_tenant_ko.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
#[transition]
async fn set_tenant_schema(input: CreateOrder, bus: &mut Bus) -> Outcome<CreateOrder, String> {
    let tenant = bus.require::<TenantContext>().clone();
    let pool = bus.require::<DbPool>().0.clone();

    // 이 커넥션의 search_path 설정
    let schema = format!("tenant_{}", tenant.tenant_id.replace('-', "_"));
    try_outcome!(
        sqlx::query(&format!("SET search_path TO {schema}, public"))
            .execute(&pool)
            .await
    );

    Outcome::next(input)
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
fn _example(bus: &mut Bus) {
// 시작 시 한 번 구성 (tenant id -> pool), 요청마다 읽기 전용
#[derive(Debug, Clone)]
pub struct TenantPoolRegistry(pub std::sync::Arc<std::collections::HashMap<String, PgPool>>);

// bus_injector 또는 Guard에서:
let pool = {
    let registry = bus.require::<TenantPoolRegistry>();
    let tenant = bus.require::<TenantContext>();
    registry.0.get(&tenant.tenant_id).cloned()
};
if let Some(pool) = pool {
    bus.insert(DbPool(pool));
}
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 10: same code as docs/03_guides/cookbook_multi_tenant.md block 10

// docs/03_guides/cookbook_multi_tenant_ko.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
use async_trait::async_trait;
#[derive(Debug, Clone)]
pub struct TenantRateLimitGuard<T> {
    counters: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (u64, std::time::Instant)>>>,
    _marker: std::marker::PhantomData<T>,
}

impl<T> TenantRateLimitGuard<T> {
    pub fn new() -> Self {
        Self { counters: Default::default(), _marker: std::marker::PhantomData }
    }
}

#[async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantRateLimitGuard<T> {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        let tenant = bus.require::<TenantContext>();

        let (limit, window) = match tenant.plan {
            TenantPlan::Free => (100u64, std::time::Duration::from_secs(60)),
            TenantPlan::Pro => (1_000, std::time::Duration::from_secs(60)),
            TenantPlan::Enterprise => (10_000, std::time::Duration::from_secs(60)),
        };

        let exceeded = {
            let mut counters = self.counters.lock().expect("rate-limit counters poisoned");
            let entry = counters
                .entry(tenant.tenant_id.clone())
                .or_insert((0, std::time::Instant::now()));

            // 윈도우 만료 시 리셋
            if entry.1.elapsed() > window {
                entry.0 = 0;
                entry.1 = std::time::Instant::now();
            }

            entry.0 += 1;
            entry.0 > limit
        };

        if exceeded {
            Outcome::fault("429 Too Many Requests: 테넌트 레이트 리밋 초과".into())
        } else {
            Outcome::next(input)
        }
    }
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
#[derive(Debug, Clone)] pub struct TenantGuard<T>(std::marker::PhantomData<T>);
impl<T> TenantGuard<T> { pub fn new() -> Self { Self(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantGuard<T> {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: T, _r: &(), bus: &mut Bus) -> Outcome<T, String> { todo!() }
}
#[derive(Debug, Clone)] pub struct TenantRateLimitGuard<T>(std::marker::PhantomData<T>);
impl<T> TenantRateLimitGuard<T> { pub fn new() -> Self { Self(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantRateLimitGuard<T> {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: T, _r: &(), bus: &mut Bus) -> Outcome<T, String> { todo!() }
}
#[derive(Debug, Clone)] pub struct ListOrders;
#[async_trait::async_trait]
impl Transition<(), Vec<Order>> for ListOrders {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _r: &(), bus: &mut Bus) -> Outcome<Vec<Order>, String> { todo!() }
}
#[transition] async fn validate_order(order: CreateOrder) -> Outcome<CreateOrder, String> { todo!(); }
#[transition] async fn persist_order(order: CreateOrder) -> Outcome<String, String> { todo!(); }
use ranvier_http::prelude::*;
use ranvier_guard::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let pool = sqlx::PgPool::connect(&std::env::var("DATABASE_URL")?).await?;

    Ranvier::http()
        .bind("0.0.0.0:8080")
        .bus_injector({
            let pool = pool.clone();
            move |parts: &http::request::Parts, bus: &mut Bus| {
                bus.insert(DbPool(pool.clone()));
                // TenantGuard를 위해 원시 헤더를 주입
                let headers: Vec<(String, String)> = parts.headers.iter()
                    .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect();
                bus.insert(headers);
            }
        })
        // 글로벌 Guard
        .guard(RequestIdGuard::<()>::new())
        .guard(AccessLogGuard::<()>::new())
        .guard(CorsGuard::<()>::permissive())
        // 라우트 — 모든 Transition에서 bus.require::<TenantContext>() 가능
        .post_typed("/api/orders", order_pipeline())
        .get_json_out("/api/orders", list_orders_pipeline())
        .run(())
        .await?;

    Ok(())
}

// TenantGuard와 TenantRateLimitGuard는 Transition이므로 각 테넌트 라우트
// 파이프라인이 이들로 시작한다 (`.guard()`는 내장 HTTP Guard만 받는다).
fn order_pipeline() -> Axon<CreateOrder, String, String, ()> {
    Axon::typed::<CreateOrder, String>("create-order")
        .then(TenantGuard::new())          // TenantContext 추출
        .then(TenantRateLimitGuard::new()) // 테넌트별 레이트 리밋
        .then(validate_order)
        .then(persist_order)
}

fn list_orders_pipeline() -> Axon<(), Vec<Order>, String, ()> {
    Axon::simple::<String>("list-orders")
        .then(TenantGuard::new())
        .then(TenantRateLimitGuard::new())
        .then(ListOrders)
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
use ranvier_audit::{AuditEvent, AuditLogger, InMemoryAuditSink};

#[transition]
async fn audit_order_created(result: String, bus: &mut Bus) -> Outcome<String, String> {
    let tenant = bus.require::<TenantContext>().clone();
    let audit = bus.require::<AuditLogger<InMemoryAuditSink>>().clone();

    let event = AuditEvent::new(
        uuid::Uuid::new_v4().to_string(),
        tenant.tenant_id.clone(),
        "order.created".into(),
        result.clone(),
    );
    if let Err(e) = audit.log(event).await {
        return Outcome::fault(format!("테넌트 감사 기록 실패: {e}"));
    }

    Outcome::next(result)
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
#[derive(Debug, Clone)] pub struct ListOrders;
#[async_trait::async_trait]
impl Transition<(), Vec<Order>> for ListOrders {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: (), _r: &(), bus: &mut Bus) -> Outcome<Vec<Order>, String> { todo!() }
}
async fn test_pool() -> PgPool { todo!() }
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_tenant_isolation() {
    let mut bus_a = Bus::new();
    bus_a.insert(TenantContext::new("tenant-a", TenantPlan::Pro));
    bus_a.insert(DbPool(test_pool().await));

    let mut bus_b = Bus::new();
    bus_b.insert(TenantContext::new("tenant-b", TenantPlan::Free));
    bus_b.insert(DbPool(test_pool().await));

    let transition = ListOrders;

    let result_a = transition.run((), &(), &mut bus_a).await;
    let result_b = transition.run((), &(), &mut bus_b).await;

    // 각 테넌트는 자신의 데이터만 볼 수 있는지 검증
    match (&result_a, &result_b) {
        (Outcome::Next(orders_a), Outcome::Next(orders_b)) => {
            assert!(orders_a.iter().all(|o| o.tenant_id == "tenant-a"));
            assert!(orders_b.iter().all(|o| o.tenant_id == "tenant-b"));
        }
        _ => panic!("둘 다 성공해야 함"),
    }
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
#[derive(Debug, Clone)] pub struct TenantGuard<T>(std::marker::PhantomData<T>);
impl<T> TenantGuard<T> { pub fn new() -> Self { Self(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantGuard<T> {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: T, _r: &(), bus: &mut Bus) -> Outcome<T, String> { todo!() }
}
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_missing_tenant_header() {
    let mut bus = Bus::new();
    // 헤더 미주입 — TenantGuard가 거부해야 함
    bus.insert::<Vec<(String, String)>>(vec![]);

    let guard = TenantGuard::<String>::new();
    let result = guard.run("input".into(), &(), &mut bus).await;

    assert!(matches!(result, Outcome::Fault(_)));
}

#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_valid_tenant_header() {
    let mut bus = Bus::new();
    bus.insert(vec![
        ("x-tenant-id".to_string(), "pro-acme".to_string()),
    ]);

    let guard = TenantGuard::<String>::new();
    let result = guard.run("input".into(), &(), &mut bus).await;

    assert!(matches!(result, Outcome::Next(_)));

    let ctx = bus.get_cloned::<TenantContext>().expect("Bus에 있어야 함");
    assert_eq!(ctx.tenant_id, "pro-acme");
    assert_eq!(ctx.plan, TenantPlan::Pro);
}
}

// docs/03_guides/cookbook_multi_tenant_ko.md block 16
#[rustfmt::skip]
mod b16 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Debug, Clone, PartialEq, Eq, Hash)] pub struct TenantContext { pub tenant_id: String, pub plan: TenantPlan }
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum TenantPlan { Free, Pro, Enterprise }
impl TenantContext { pub fn new(tenant_id: impl Into<String>, plan: TenantPlan) -> Self { Self { tenant_id: tenant_id.into(), plan } } }
#[derive(Debug, Clone)] pub struct DbPool(pub PgPool);
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)] pub struct CreateOrder { pub product_id: String, pub quantity: i32 }
#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)] pub struct Order { pub id: i64, pub tenant_id: String, pub product_id: String, pub quantity: i32, pub status: String }
#[derive(Debug, Clone)] pub struct TenantRateLimitGuard<T>(std::marker::PhantomData<T>);
impl<T> TenantRateLimitGuard<T> { pub fn new() -> Self { Self(std::marker::PhantomData) } }
#[async_trait::async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for TenantRateLimitGuard<T> {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: T, _r: &(), bus: &mut Bus) -> Outcome<T, String> { todo!() }
}
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_free_tenant_rate_limit() {
    let guard = TenantRateLimitGuard::<String>::new();

    let mut bus = Bus::new();
    bus.insert(TenantContext::new("free-user", TenantPlan::Free));

    // 처음 100개 요청은 통과해야 함
    for _ in 0..100 {
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
    }

    // 101번째는 거부되어야 함
    let result = guard.run("ok".into(), &(), &mut bus).await;
    assert!(matches!(result, Outcome::Fault(_)));
}
}
