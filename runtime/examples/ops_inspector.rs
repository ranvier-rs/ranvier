//! Operations-layer demo (M435 U6): an Inspector that lists open workflows and
//! diagnoses them, over the six stored incidents of the DIAG-CMP-01 experiment
//! (`tests/fixtures/diag_cmp_01`). Try it with the CLI:
//!
//! ```text
//! cargo run -p ranvier-runtime --features inspector --example ops_inspector
//! ranvier ops open     --inspector http://127.0.0.1:3999 --token ops-demo-token --human
//! ranvier ops diagnose ord-3 --inspector http://127.0.0.1:3999 --token ops-demo-token --human
//! ```
//!
//! The workflow here only labels the steps; nothing is executed. The token is
//! a local demo value.
use async_trait::async_trait;
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_inspector::Inspector;
use ranvier_runtime::Axon;
use ranvier_runtime::persistence::{InMemoryPersistenceStore, PersistedTrace, PersistenceStore};
use std::sync::Arc;

macro_rules! step {
    ($name:ident) => {
        #[derive(Clone)]
        struct $name;
        #[async_trait]
        impl Transition<u32, u32> for $name {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
                Outcome::Next(input)
            }
        }
    };
}
step!(ReserveStock);
step!(ChargePayment);
step!(BookShipment);
step!(NotifyCustomer);

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/diag_cmp_01");
    let store = InMemoryPersistenceStore::new();
    for order in 1..=6 {
        let text = std::fs::read_to_string(format!("{fixtures}/ord-{order}.json"))?;
        let trace: PersistedTrace = serde_json::from_str(&text)?;
        for event in trace.events {
            store.append(event).await?;
        }
        if let Some(completion) = trace.completion {
            store.complete(&trace.trace_id, completion).await?;
        }
    }
    let axon = Axon::<u32, u32, String>::new("fulfillment")
        .then(ReserveStock)
        .then(ChargePayment)
        .then(BookShipment)
        .then(NotifyCustomer)
        .with_persistence_store(store);
    let port = std::env::var("OPS_DEMO_PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(3999);
    eprintln!("Inspector on http://127.0.0.1:{port} (token: ops-demo-token)");
    Inspector::new(axon.schematic().clone(), port)
        .with_mode("dev")
        .with_auth_enforcement(true)
        .with_bearer_token("ops-demo-token")
        // The reference app sends idempotency keys for these provider calls.
        .with_rerun_safe_steps(["ReserveStock", "ChargePayment", "NotifyCustomer"])
        .with_diagnosis_fault_payload(true)
        .with_state_inspector(Arc::new(axon))
        .serve()
        .await?;
    Ok(())
}
