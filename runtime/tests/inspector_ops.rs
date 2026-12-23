//! M435 U6 (O2): the Axon's `StateInspector` implementation of the open-trace
//! list and the diagnosis (the Inspector's `/api/v1/open` and
//! `/api/v1/diagnosis/:trace_id` call these).
#![cfg(feature = "inspector")]

use ranvier_core::{Bus, Outcome, Transition};
use ranvier_inspector::{DiagnoseRequest, OpenTraceRequest, StateInspector, StateQueryError};
use ranvier_runtime::Axon;
use ranvier_runtime::persistence::*;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Charge;
#[async_trait::async_trait]
impl Transition<u32, u32> for Charge {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(input + 1)
    }
}

/// Loses the first result acknowledgement: the trace keeps an open intent.
struct LoseResult {
    inner: InMemoryPersistenceStore,
    armed: Mutex<bool>,
}
#[async_trait::async_trait]
impl PersistenceStore for LoseResult {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let lose = {
            let mut armed = self.armed.lock().unwrap();
            let hit = *armed && envelope.event_type == PersistenceEventType::Result;
            if hit {
                *armed = false;
            }
            hit
        };
        if lose {
            anyhow::bail!("lost acknowledgement");
        }
        self.inner.append(envelope).await
    }
    async fn load(&self, id: &str) -> anyhow::Result<Option<PersistedTrace>> {
        self.inner.load(id).await
    }
    async fn resume(&self, id: &str, step: u64) -> anyhow::Result<ResumeCursor> {
        self.inner.resume(id, step).await
    }
    async fn complete(&self, id: &str, completion: CompletionState) -> anyhow::Result<()> {
        self.inner.complete(id, completion).await
    }
    async fn save_intervention(&self, id: &str, i: Intervention) -> anyhow::Result<()> {
        self.inner.save_intervention(id, i).await
    }
}

#[tokio::test]
async fn axon_lists_and_diagnoses_its_own_traces() {
    let backing = InMemoryPersistenceStore::new();
    let runner = Axon::<u32, u32, String>::new("payments").then(Charge);
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("pay-1"));
    bus.insert(PersistenceHandle::from_arc(Arc::new(LoseResult {
        inner: backing.clone(),
        armed: Mutex::new(true),
    })));
    let _ = runner.execute(1, &(), &mut bus).await;

    // A trace of another circuit in the same store is not listed.
    let other = Axon::<u32, u32, String>::new("refunds").then(Charge);
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("ref-1"));
    bus.insert(PersistenceHandle::from_arc(Arc::new(LoseResult {
        inner: backing.clone(),
        armed: Mutex::new(true),
    })));
    let _ = other.execute(1, &(), &mut bus).await;

    // The Inspector side: a separately built Axon of the same circuit.
    let inspector_axon = Axon::<u32, u32, String>::new("payments")
        .then(Charge)
        .with_persistence_store(backing.clone());
    let page = inspector_axon
        .list_open(&OpenTraceRequest::default())
        .await
        .unwrap();
    assert_eq!(page["traces"].as_array().unwrap().len(), 1);
    assert_eq!(page["traces"][0]["trace_id"], "pay-1");
    assert_eq!(page["traces"][0]["reason"], "pending_intent");
    assert_eq!(page["traces"][0]["pending_step"], 1);

    let mut request = DiagnoseRequest::default();
    request.rerun_safe = vec!["Charge".into()];
    let diagnosis = inspector_axon.diagnose("pay-1", &request).await.unwrap();
    assert_eq!(diagnosis["kind"], "ranvier.diagnosis.v1");
    assert_eq!(diagnosis["schematic_match"], true);
    assert_eq!(diagnosis["cause"], "interrupted");
    assert_eq!(diagnosis["steps"][0]["label"], "Charge");
    assert_eq!(diagnosis["steps"][0]["effect"], "unknown");
    assert_eq!(diagnosis["next"][0]["action"], "confirm_external");
    assert_eq!(diagnosis["next"][0]["rerun_safe"], true);

    assert_eq!(
        inspector_axon
            .diagnose("nope", &DiagnoseRequest::default())
            .await
            .unwrap_err(),
        StateQueryError::NotFound
    );
    let unconfigured = Axon::<u32, u32, String>::new("payments").then(Charge);
    assert_eq!(
        unconfigured
            .list_open(&OpenTraceRequest::default())
            .await
            .unwrap_err(),
        StateQueryError::NotConfigured
    );
}

#[tokio::test]
async fn an_axon_with_a_store_records_its_executions() {
    let store = InMemoryPersistenceStore::new();
    let axon = Axon::<u32, u32, String>::new("payments")
        .then(Charge)
        .with_persistence_store(store.clone());
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("pay-1"));
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(
        matches!(
            report,
            ranvier_runtime::ExecutionReport::Recorded {
                result: Outcome::Next(2),
                ..
            }
        ),
        "{report:?}"
    );
    let trace = store.load("pay-1").await.unwrap().unwrap();
    assert_eq!(trace.completion, Some(CompletionState::Success));

    // The store does not stay on the Bus: another Axon records nothing.
    assert!(!bus.has::<PersistenceHandle>());
    bus.insert(PersistenceTraceId::new("ref-1"));
    let _ = Axon::<u32, u32, String>::new("refunds")
        .then(Charge)
        .execute(1, &(), &mut bus)
        .await;
    assert!(store.load("ref-1").await.unwrap().is_none());
}

#[tokio::test]
async fn a_lost_write_to_the_axons_own_store_is_reported() {
    let backing = InMemoryPersistenceStore::new();
    let axon = Axon::<u32, u32, String>::new("payments")
        .then(Charge)
        .with_persistence_store(LoseResult {
            inner: backing.clone(),
            armed: Mutex::new(true),
        });
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("pay-1"));
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(
        matches!(report, ranvier_runtime::ExecutionReport::Unconfirmed { .. }),
        "{report:?}"
    );
    let trace = backing.load("pay-1").await.unwrap().unwrap();
    assert_eq!(trace.completion, None);
}

#[tokio::test]
async fn a_store_on_the_bus_takes_precedence_over_the_axons_own() {
    let own = InMemoryPersistenceStore::new();
    let given = InMemoryPersistenceStore::new();
    let axon = Axon::<u32, u32, String>::new("payments")
        .then(Charge)
        .with_persistence_store(own.clone());
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("pay-1"));
    bus.insert(PersistenceHandle::from_store(given.clone()));
    let _ = axon.execute(1, &(), &mut bus).await;
    assert!(given.load("pay-1").await.unwrap().is_some());
    assert!(own.load("pay-1").await.unwrap().is_none());
    assert!(bus.has::<PersistenceHandle>());
}
