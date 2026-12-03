// Generated from docs/03_guides/version_migration.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/version_migration.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
macro_rules! step {
    ($name:ident) => {
        #[derive(Clone)]
        struct $name;
        #[async_trait::async_trait]
        impl Transition<u32, u32> for $name {
            type Error = String;
            type Resources = ();
            async fn run(&self, state: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
                Outcome::next(state)
            }
        }
    };
}
step!(ReserveStock);
step!(ChargeCard);
step!(ShipOrder);
fn _example() {
let checkout = Axon::<u32, u32, String>::new("checkout")
    .with_version("2.1")
    .then(ReserveStock)
    .then(ChargeCard)
    .then(ShipOrder);
let _ = checkout;
}
}

// docs/03_guides/version_migration.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier::core::schematic::{MigrationRegistry, MigrationStrategy, SnapshotMigration};
async fn _example(store: InMemoryPersistenceStore, checkout: Axon<u32, u32, String>, order_input: u32) {
let mut registry = MigrationRegistry::new("checkout");
registry.register(SnapshotMigration {
    name: Some("2.1 -> 2.2: fraud check before charging".into()),
    from_version: "2.1".into(),
    to_version: "2.2".into(),
    default_strategy: MigrationStrategy::ResumeFromStart,
    node_mapping: Default::default(),
    payload_mapper: None,
});

let mut bus = Bus::new();
bus.insert(PersistenceHandle::from_store(store.clone()));
bus.insert(PersistenceTraceId::new("order-1042"));
bus.insert(registry);
let report = checkout.execute(order_input, &(), &mut bus).await;
let _ = report;
}
}

// docs/03_guides/version_migration.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::core::schematic::{MigrationStrategy, SchemaMigrationMapper, SnapshotMigration};
use std::sync::Arc;
fn _example() -> SnapshotMigration {
/// 2.3 added `currency` to the order passed between nodes.
struct AddCurrency;

impl SchemaMigrationMapper for AddCurrency {
    fn map_state(&self, old: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let mut order = old.clone();
        if order.get("currency").is_none() {
            order["currency"] = serde_json::json!("KRW");
        }
        Ok(order)
    }
}

let migration = SnapshotMigration {
    name: Some("2.2 -> 2.3: currency on orders".into()),
    from_version: "2.2".into(),
    to_version: "2.3".into(),
    default_strategy: MigrationStrategy::FallbackToNode("ChargeCard".into()),
    node_mapping: Default::default(),
    payload_mapper: Some(Arc::new(AddCurrency)),
};
migration
}
}

// docs/03_guides/version_migration.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier::core::schematic::MigrationRegistry;
use ranvier::runtime::replay::replay_and_recover;
async fn _example(store: &dyn PersistenceStore, registry: &MigrationRegistry) -> anyhow::Result<()> {
let recovered = replay_and_recover(store, "order-1042", "2.3", registry).await?;
println!(
    "{} -> {} via {:?}, last node {:?}",
    recovered.original_version,
    recovered.target_version,
    recovered.migration_hops,
    recovered.last_node_id,
);
Ok(())
}
}
