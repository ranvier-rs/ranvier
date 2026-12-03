// Generated from docs/03_guides/cookbook_saga_compensation.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_saga_compensation.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
macro_rules! stub {
    ($n:ident: $i:ty => $o:ty) => { stub!($n: $i => $o, ()); };
    ($n:ident: $i:ty => $o:ty, $r:ty) => {
        #[derive(Clone)] struct $n;
        #[async_trait::async_trait]
        impl Transition<$i, $o> for $n {
            type Error = String;
            type Resources = $r;
            async fn run(&self, _i: $i, _r: &$r, _b: &mut Bus) -> Outcome<$o, String> { todo!() }
        }
    };
}
#[derive(Clone, Serialize, Deserialize)] struct OrderItems;
#[derive(Clone, Serialize, Deserialize)] struct PaymentAuth;
#[derive(Clone, Serialize, Deserialize)] struct Shipment;
stub!(ValidateOrder: () => OrderItems);
stub!(ReserveInventory: OrderItems => OrderItems);
stub!(ReleaseInventory: OrderItems => ());
stub!(AuthorizePayment: OrderItems => PaymentAuth);
stub!(RefundPayment: OrderItems => ());
stub!(ArrangeShipping: PaymentAuth => Shipment);
stub!(CancelShipment: PaymentAuth => ());
stub!(CompleteOrder: Shipment => String);
fn _example() {
use ranvier_runtime::Axon;

let order_saga = Axon::simple::<String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(ValidateOrder)
    .then_compensated(ReserveInventory, ReleaseInventory)
    .then_compensated(AuthorizePayment, RefundPayment)
    .then_compensated(ArrangeShipping, CancelShipment)
    .then(CompleteOrder);
}
}

// docs/03_guides/cookbook_saga_compensation.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] pub struct OrderItem { pub product_id: String, pub quantity: u32 }
#[derive(Clone, Serialize, Deserialize)] pub struct OrderItems { pub items: Vec<OrderItem> }
#[derive(Clone)] pub struct ReservationIds(pub Vec<String>);
pub struct PaymentClient;
impl PaymentClient {
    pub async fn authorize(&self, req: &PaymentRequest) -> Result<PaymentAuth, String> { todo!() }
    pub async fn refund(&self, payment_id: &str) -> Result<(), String> { todo!() }
}
pub struct AppResources { pub db_pool: sqlx::PgPool, pub payment_client: PaymentClient }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentRequest { pub amount_cents: u64 }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentAuth { pub id: String }
#[derive(Clone)] pub struct PaymentId(pub String);
use async_trait::async_trait;
use ranvier_core::prelude::*;

#[derive(Clone)]
struct ReserveInventory;

#[async_trait]
impl Transition<OrderItems, OrderItems> for ReserveInventory {
    type Error = String;
    type Resources = AppResources;

    async fn run(
        &self,
        input: OrderItems,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<OrderItems, Self::Error> {
        let pool = &resources.db_pool;
        for item in &input.items {
            try_outcome!(
                sqlx::query("UPDATE products SET stock = stock - $1 WHERE id = $2")
                    .bind(item.quantity as i32)
                    .bind(&item.product_id)
                    .execute(pool)
                    .await,
                "inventory reservation failed"
            );
        }
        bus.insert(ReservationIds(input.items.iter().map(|i| i.product_id.clone()).collect()));
        Outcome::next(input)
    }
}

#[derive(Clone)]
struct ReleaseInventory;

#[async_trait]
impl Transition<OrderItems, ()> for ReleaseInventory {
    type Error = String;
    type Resources = AppResources;

    async fn run(
        &self,
        input: OrderItems,
        resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<(), Self::Error> {
        let pool = &resources.db_pool;
        for item in &input.items {
            // Idempotent: adding stock back is safe even if called twice
            try_outcome!(
                sqlx::query("UPDATE products SET stock = stock + $1 WHERE id = $2")
                    .bind(item.quantity as i32)
                    .bind(&item.product_id)
                    .execute(pool)
                    .await,
                "inventory release failed"
            );
        }
        Outcome::next(())
    }
}
}

// docs/03_guides/cookbook_saga_compensation.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
pub struct PaymentClient;
impl PaymentClient {
    pub async fn authorize(&self, req: &PaymentRequest) -> Result<PaymentAuth, String> { todo!() }
    pub async fn refund(&self, payment_id: &str) -> Result<(), String> { todo!() }
}
pub struct AppResources { pub db_pool: sqlx::PgPool, pub payment_client: PaymentClient }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentRequest { pub amount_cents: u64 }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentAuth { pub id: String }
#[derive(Clone)] pub struct PaymentId(pub String);
#[derive(Clone)]
struct RefundPayment;

#[async_trait]
impl Transition<PaymentRequest, ()> for RefundPayment {
    type Error = String;
    type Resources = AppResources;

    async fn run(
        &self,
        input: PaymentRequest,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<(), Self::Error> {
        let payment_id = bus.get_cloned::<PaymentId>()
            .map(|p| p.0)
            .unwrap_or_default();

        // Retry up to 3 times for transient failures
        let mut attempts = 0;
        loop {
            match resources.payment_client.refund(&payment_id).await {
                Ok(_) => break,
                Err(e) if attempts < 3 => {
                    attempts += 1;
                    tracing::warn!("refund attempt {} failed: {}", attempts, e);
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                Err(e) => {
                    tracing::error!("refund failed after 3 attempts: {}", e);
                    return Outcome::fault(format!("refund failed: {}", e));
                }
            }
        }
        Outcome::next(())
    }
}
}

// docs/03_guides/cookbook_saga_compensation.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
macro_rules! stub {
    ($n:ident: $i:ty => $o:ty) => { stub!($n: $i => $o, ()); };
    ($n:ident: $i:ty => $o:ty, $r:ty) => {
        #[derive(Clone)] struct $n;
        #[async_trait::async_trait]
        impl Transition<$i, $o> for $n {
            type Error = String;
            type Resources = $r;
            async fn run(&self, _i: $i, _r: &$r, _b: &mut Bus) -> Outcome<$o, String> { todo!() }
        }
    };
}
#[derive(Clone, Serialize, Deserialize)] struct Input;
#[derive(Clone, Serialize, Deserialize)] struct Enriched;
#[derive(Clone, Serialize, Deserialize)] struct Record;
#[derive(Clone, Serialize, Deserialize)] struct Notified;
stub!(ValidateInput: () => Input);
stub!(EnrichData: Input => Enriched);
stub!(PersistRecord: Enriched => Record);
stub!(DeleteRecord: Enriched => ());
stub!(SendNotification: Record => Notified);
stub!(RevokeNotification: Record => ());
stub!(FormatResponse: Notified => String);
fn _example() {
let pipeline = Axon::simple::<String>("mixed-pipeline")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(ValidateInput)                               // no compensation: read-only
    .then(EnrichData)                                  // no compensation: read-only
    .then_compensated(PersistRecord, DeleteRecord)     // has side effect
    .then_compensated(SendNotification, RevokeNotification) // has side effect
    .then(FormatResponse);                             // no compensation: formatting
}
}

// docs/03_guides/cookbook_saga_compensation.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
pub struct PaymentClient;
impl PaymentClient {
    pub async fn authorize(&self, req: &PaymentRequest) -> Result<PaymentAuth, String> { todo!() }
    pub async fn refund(&self, payment_id: &str) -> Result<(), String> { todo!() }
}
pub struct AppResources { pub db_pool: sqlx::PgPool, pub payment_client: PaymentClient }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentRequest { pub amount_cents: u64 }
#[derive(Clone, Serialize, Deserialize)] pub struct PaymentAuth { pub id: String }
#[derive(Clone)] pub struct PaymentId(pub String);
#[derive(Clone)] struct AuthorizePayment;
#[derive(Clone)] struct RefundPayment;
// Forward: writes PaymentId to Bus
#[async_trait]
impl Transition<PaymentRequest, PaymentAuth> for AuthorizePayment {
    type Error = String;
    type Resources = AppResources;

    async fn run(&self, input: PaymentRequest, res: &Self::Resources, bus: &mut Bus)
        -> Outcome<PaymentAuth, Self::Error>
    {
        let auth = try_outcome!(res.payment_client.authorize(&input).await);
        bus.insert(PaymentId(auth.id.clone()));  // saved for compensation
        Outcome::next(auth)
    }
}

// Compensation: reads PaymentId from Bus
#[async_trait]
impl Transition<PaymentRequest, ()> for RefundPayment {
    type Error = String;
    type Resources = AppResources;

    async fn run(&self, input: PaymentRequest, res: &Self::Resources, bus: &mut Bus)
        -> Outcome<(), Self::Error>
    {
        let payment_id = bus.require::<PaymentId>();  // guaranteed by forward step
        try_outcome!(res.payment_client.refund(&payment_id.0).await);
        Outcome::next(())
    }
}
}

// docs/03_guides/cookbook_saga_compensation.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)] struct ClaimRequest;
#[derive(Clone, Serialize, Deserialize)] struct Claim;
#[transition] async fn validate_policy(r: ClaimRequest) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn assess_damage(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn void_assessment(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn approve_payout(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn revoke_approval(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn schedule_disbursement(c: Claim) -> Outcome<Claim, String> { todo!(); }
#[transition] async fn cancel_disbursement(c: Claim) -> Outcome<(), String> { todo!(); }
#[transition] async fn close_claim(c: Claim) -> Outcome<String, String> { todo!(); }
fn _example() {
let claim_saga = Axon::typed::<ClaimRequest, String>("claim-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(validate_policy)
    .then_compensated(assess_damage, void_assessment)
    .then_compensated(approve_payout, revoke_approval)
    .then_compensated(schedule_disbursement, cancel_disbursement)
    .then(close_claim);
}
}

// docs/03_guides/cookbook_saga_compensation.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
macro_rules! stub {
    ($n:ident: $i:ty => $o:ty) => { stub!($n: $i => $o, ()); };
    ($n:ident: $i:ty => $o:ty, $r:ty) => {
        #[derive(Clone)] struct $n;
        #[async_trait::async_trait]
        impl Transition<$i, $o> for $n {
            type Error = String;
            type Resources = $r;
            async fn run(&self, _i: $i, _r: &$r, _b: &mut Bus) -> Outcome<$o, String> { todo!() }
        }
    };
}
#[derive(Clone, Serialize, Deserialize)] struct OrderItems;
#[derive(Clone, Serialize, Deserialize)] struct PaymentAuth;
#[derive(Clone, Serialize, Deserialize)] struct Shipment;
stub!(ValidateOrder: () => OrderItems);
stub!(ReserveInventory: OrderItems => OrderItems);
stub!(ReleaseInventory: OrderItems => ());
stub!(AuthorizePayment: OrderItems => PaymentAuth);
stub!(RefundPayment: OrderItems => ());
stub!(ArrangeShipping: PaymentAuth => Shipment);
stub!(CancelShipment: PaymentAuth => ());
stub!(CompleteOrder: Shipment => String);
fn _example(pool: sqlx::PgPool) {
use ranvier_runtime::{Axon, PostgresPersistenceStore};

let saga = Axon::simple::<String>("durable-order")
    .with_saga_policy(SagaPolicy::Enabled)
    .with_persistence_store(PostgresPersistenceStore::new(pool.clone()))
    .then(ValidateOrder)
    .then_compensated(ReserveInventory, ReleaseInventory)
    .then_compensated(AuthorizePayment, RefundPayment)
    .then_compensated(ArrangeShipping, CancelShipment)
    .then(CompleteOrder);
}
}

// docs/03_guides/cookbook_saga_compensation.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
macro_rules! stub {
    ($n:ident: $i:ty => $o:ty) => { stub!($n: $i => $o, ()); };
    ($n:ident: $i:ty => $o:ty, $r:ty) => {
        #[derive(Clone)] struct $n;
        #[async_trait::async_trait]
        impl Transition<$i, $o> for $n {
            type Error = String;
            type Resources = $r;
            async fn run(&self, _i: $i, _r: &$r, _b: &mut Bus) -> Outcome<$o, String> { todo!() }
        }
    };
}
#[derive(Clone, Serialize, Deserialize)] struct OrderItems;
#[derive(Clone, Serialize, Deserialize)] struct PaymentAuth;
#[derive(Clone, Serialize, Deserialize)] struct Shipment;
#[derive(Clone)] struct DbPool(sqlx::PgPool);
stub!(ReserveInventory: OrderItems => OrderItems);
stub!(ReleaseInventory: OrderItems => ());
stub!(AuthorizePayment: OrderItems => PaymentAuth);
stub!(RefundPayment: OrderItems => ());
stub!(FailingShipment: PaymentAuth => Shipment);
stub!(CancelShipment: PaymentAuth => ());
async fn test_pool() -> sqlx::PgPool { todo!() }
fn sample_items() -> OrderItems { todo!() }
async fn get_product_stock(pool: &sqlx::PgPool, product_id: &str) -> i64 { todo!() }
use ranvier_runtime::ExecutionReport;

#[tokio::test] #[ignore = "docs-snippets: compile-only"]
async fn test_saga_compensation_on_shipping_failure() {
    let pool = test_pool().await;
    let mut bus = Bus::new();
    bus.insert(DbPool(pool.clone()));

    // FailingShipment returns a fault, so the completed steps are compensated.
    let saga = Axon::typed::<OrderItems, String>("test-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then_compensated(ReserveInventory, ReleaseInventory)
        .then_compensated(AuthorizePayment, RefundPayment)
        .then_compensated(FailingShipment, CancelShipment);

    let report = saga.execute(sample_items(), &(), &mut bus).await;
    let ExecutionReport::Unpersisted { result, .. } = report else {
        panic!("expected an execution without persistence");
    };
    assert!(result.is_fault());

    // Verify compensations ran: inventory should be released
    let stock = get_product_stock(&pool, "prod-1").await;
    assert_eq!(stock, 100); // back to original
}
}
