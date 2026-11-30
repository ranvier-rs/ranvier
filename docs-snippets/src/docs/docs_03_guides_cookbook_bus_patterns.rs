// Generated from docs/03_guides/cookbook_bus_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_bus_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
fn _example(bus: &mut Bus) {
// BAD: Both insert String, the second overwrites the first
bus.insert::<String>("user-123".into());     // UserId?
bus.insert::<String>("order-456".into());    // OrderId? Overwrites UserId!
}
}

// docs/03_guides/cookbook_bus_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
fn _example(bus: &mut Bus) {
#[derive(Debug, Clone)]
struct UserId(pub String);

#[derive(Debug, Clone)]
struct OrderId(pub String);

#[derive(Debug, Clone)]
struct TenantId(pub String);

// Each type occupies its own slot in the Bus
bus.insert(UserId("user-123".into()));
bus.insert(OrderId("order-456".into()));
bus.insert(TenantId("tenant-789".into()));

// Read each independently
let user = bus.read::<UserId>();    // Some(UserId("user-123"))
let order = bus.read::<OrderId>();  // Some(OrderId("order-456"))
}
}

// docs/03_guides/cookbook_bus_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
async fn _example(
    database_url: String,
    list_users_circuit: Axon<(), serde_json::Value, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use sqlx::PgPool;

#[derive(Debug, Clone)]
struct DbPool(pub PgPool);

// Insert pool via bus_injector (runs once per request)
Ranvier::http()
    .bus_injector({
        let pool = PgPool::connect(&database_url).await?;
        move |_parts: &http::request::Parts, bus: &mut Bus| {
            bus.insert(DbPool(pool.clone()));
        }
    })
    .get("/api/users", list_users_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_bus_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone)]
struct DbPool(pub sqlx::PgPool);
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize, serde::Deserialize)]
struct User { id: i64, name: String }
struct ListUsers;
#[async_trait]
impl Transition<(), Vec<User>> for ListUsers {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        _input: (),
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<Vec<User>, Self::Error> {
        let pool = &bus.require::<DbPool>().0;
        let users = try_outcome!(
            sqlx::query_as::<_, User>("SELECT * FROM users")
                .fetch_all(pool)
                .await
        );
        Outcome::next(users)
    }
}
}

// docs/03_guides/cookbook_bus_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CreateOrder { product_id: String, quantity: u32, shipping_address: String }
fn _example() {
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;

#[derive(Debug, Clone)]
struct ValidationResult {
    is_valid: bool,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct EnrichedOrder {
    original: CreateOrder,
    tax_amount: f64,
    shipping_cost: f64,
}

let order_pipeline = Axon::typed::<CreateOrder, String>("order-pipeline")
    // Step 1: Validate and write result to Bus
    .then_fn("validate", |order, bus| {
        let result = ValidationResult {
            is_valid: order.quantity > 0,
            warnings: vec![],
        };
        bus.insert(result.clone());
        if result.is_valid {
            Outcome::next(order)
        } else {
            Outcome::fault("Validation failed".to_string())
        }
    })
    // Step 2: Enrich and write enriched data to Bus
    .then_fn("enrich", |order, bus| {
        let enriched = EnrichedOrder {
            tax_amount: order.quantity as f64 * 0.08,
            shipping_cost: 5.99,
            original: order,
        };
        bus.insert(enriched.clone());
        Outcome::next(enriched)
    })
    // Step 3: Read both previous results
    .then_fn("finalize", |enriched, bus| {
        let validation = bus.require::<ValidationResult>();
        let total = enriched.tax_amount + enriched.shipping_cost;
        Outcome::next(format!(
            "Order confirmed: ${:.2} total, {} warnings",
            total,
            validation.warnings.len()
        ))
    });
}
}

// docs/03_guides/cookbook_bus_patterns.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
fn _example() {
use ranvier_guard::prelude::*;

let circuit = Axon::simple::<String>("user-info")
    .then_fn("read-auth", |_input, bus| {
        // AuthGuard inserts IamIdentity after successful authentication
        let identity = bus.get_cloned::<ranvier_core::iam::IamIdentity>();
        let subject = identity.map(|id| id.subject)
            .unwrap_or_else(|_| "anonymous".into());

        // RequestIdGuard inserts RequestId (UUID v4)
        let request_id = bus.get_cloned::<RequestId>()
            .map(|r| r.0)
            .unwrap_or_default();

        // CompressionGuard inserts CompressionConfig
        let encoding = bus.read::<CompressionConfig>()
            .map(|c| c.encoding.as_str())
            .unwrap_or("identity");

        Outcome::next(format!(
            "user={}, request={}, encoding={}",
            subject, request_id, encoding
        ))
    });
}
}

// docs/03_guides/cookbook_bus_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_guard::prelude::AuthorizationHeader;
#[derive(Debug, Clone)]
struct UserId(pub String);
#[derive(Debug, Clone)]
struct DbPool(pub sqlx::PgPool);
fn _example(bus: &mut ranvier_core::bus::Bus) {
use ranvier_core::bus::{Bus, BusAccessPolicy, BusTypeRef};

// Allow only specific types
let policy = BusAccessPolicy::allow_only(vec![
    BusTypeRef::of::<UserId>(),
    BusTypeRef::of::<DbPool>(),
]);
bus.set_access_policy("load-user", Some(policy));

// Or deny specific sensitive types
let policy = BusAccessPolicy::deny_only(vec![
    BusTypeRef::of::<AuthorizationHeader>(),
]);
bus.set_access_policy("load-user", Some(policy));

// Remove policy when done
bus.clear_access_policy();
}
}

// docs/03_guides/cookbook_bus_patterns.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
#[derive(Debug, Clone)]
struct DbPool(pub sqlx::PgPool);
async fn test_pool() -> sqlx::PgPool { todo!() }
#[derive(Debug, Clone)]
struct CreateOrder { product_id: String, quantity: u32, shipping_address: String }
#[derive(Debug, Clone)]
struct EnrichedOrder { original: CreateOrder, tax_amount: f64, shipping_cost: f64 }
struct EnrichOrder;
#[async_trait]
impl Transition<CreateOrder, EnrichedOrder> for EnrichOrder {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: CreateOrder, _resources: &(), _bus: &mut Bus) -> Outcome<EnrichedOrder, String> { todo!() }
}
#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_order_enrichment() {
    let mut bus = Bus::new();
    bus.insert(DbPool(test_pool().await));

    let transition = EnrichOrder;
    let input = CreateOrder {
        product_id: "prod-1".into(),
        quantity: 2,
        shipping_address: "123 Main St".into(),
    };

    let result = transition.run(input, &(), &mut bus).await;
    assert!(matches!(result, Outcome::Next(_)));

    // Verify Bus side effects
    let enriched = bus.get_cloned::<EnrichedOrder>().expect("should be in Bus");
    assert!(enriched.tax_amount > 0.0);
}
}

// docs/03_guides/cookbook_bus_patterns.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Result<(), String> {
// BEFORE (v0.42):
let pool = bus.read::<PgPool>().cloned()
    .ok_or_else(|| "PgPool missing".to_string())?;
Ok(())
}
}

// docs/03_guides/cookbook_bus_patterns.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Outcome<(), String> {
// AFTER (v0.43):
let pool = bus.get_cloned::<PgPool>().expect("PgPool");

// With try_outcome! for Outcome context:
use ranvier_core::try_outcome;
let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool not in Bus");
Outcome::next(())
}
}

// docs/03_guides/cookbook_bus_patterns.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
fn _example(bus: &Bus) -> Result<(), String> {
use ranvier_http::BusHttpExt;  // or via prelude

// Path parameter (auto-parsed): /users/:id
let id: u64 = bus.path_param("id")?;  // Result<T: FromStr, String>

// Query parameter (optional): /items?page=2
let page: Option<i64> = bus.query_param("page");

// Query with default: /items?per_page=10
let per_page: i64 = bus.query_param_or("per_page", 10);
Ok(())
}
}

// docs/03_guides/cookbook_bus_patterns.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) -> Outcome<(), String> {
let id: u64 = match bus.read::<PathParams>().and_then(|p| p.get("id")) {
    Some(raw) => match raw.parse() {
        Ok(id) => id,
        Err(_) => return Outcome::Fault("Invalid ID".into()),
    },
    None => return Outcome::Fault("Missing ID".into()),
};
Outcome::next(())
}
}

// docs/03_guides/cookbook_bus_patterns.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) -> Outcome<(), String> {
let id: u64 = match bus.path_param("id") {
    Ok(id) => id,
    Err(e) => return Outcome::Fault(e),
};
Outcome::next(())
}
}
