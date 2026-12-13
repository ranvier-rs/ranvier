//! BL-MIG-1..4 (0.54): stable node ids, workflow version separate from the
//! Schematic format, explicit CompleteOnOldVersion, replay mappers see the
//! executor's payload shape.

use ranvier_core::schematic::{
    MigrationRegistry, MigrationStrategy, SchemaMigrationMapper, SnapshotMigration,
    validate_schematic_json,
};
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_runtime::persistence::*;
use ranvier_runtime::replay::replay_and_recover;
use ranvier_runtime::{Axon, ExecutionReport};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct Reserve;
#[async_trait::async_trait]
impl Transition<u32, u32> for Reserve {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(input + 1)
    }
}

#[derive(Clone)]
struct Charge;
#[async_trait::async_trait]
impl Transition<u32, u32> for Charge {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(input * 10)
    }
}

fn orders(name: &str) -> Axon<u32, u32, String> {
    Axon::<u32, u32, String>::new(name)
        .then(Reserve)
        .then(Charge)
}

fn ids(axon: &Axon<u32, u32, String>) -> Vec<String> {
    axon.schematic()
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect()
}

#[test]
fn node_ids_are_the_same_in_every_build_and_distinct_within_one() {
    let first = ids(&orders("orders"));
    let second = ids(&orders("orders"));
    assert_eq!(
        first, second,
        "another build (process, deployment) has the same ids"
    );
    let unique: std::collections::HashSet<_> = first.iter().collect();
    assert_eq!(unique.len(), first.len());
    for id in &first {
        let parsed = uuid::Uuid::parse_str(id).expect("node id is a UUID");
        assert_eq!(parsed.get_version_num(), 8);
    }
    assert_ne!(
        first,
        ids(&orders("billing")),
        "the circuit name is part of the id"
    );
}

#[tokio::test]
async fn workflow_version_does_not_change_the_schematic_format() {
    let axon = orders("versioned").with_version("v1.1");
    let schematic = axon.schematic();
    assert_eq!(
        schematic.schema_version,
        ranvier_core::schematic::SCHEMA_VERSION
    );
    assert_eq!(schematic.workflow_version.as_deref(), Some("v1.1"));
    assert_eq!(schematic.effective_version(), "v1.1");
    // Readers (CLI, Inspector, Studio, VSCode) accept the exported document.
    let exported = serde_json::to_vec(schematic).unwrap();
    let read = validate_schematic_json(&exported).expect("exported Schematic stays readable");
    assert_eq!(read.workflow_version.as_deref(), Some("v1.1"));

    // Persisted traces record the workflow version.
    let store = InMemoryPersistenceStore::new();
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("v-1"));
    bus.insert(PersistenceHandle::from_store(store.clone()));
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(report, ExecutionReport::Recorded { .. }));
    let trace = store.load("v-1").await.unwrap().unwrap();
    assert_eq!(trace.schematic_version, "v1.1");

    // Without with_version the format version is recorded, as before.
    let plain = orders("plain");
    assert_eq!(plain.schematic().workflow_version, None);
    assert_eq!(plain.schematic().effective_version(), "2.0");
}

/// Loses the first intent acknowledgement: the trace keeps only its entry.
struct EntryOnly {
    inner: InMemoryPersistenceStore,
    armed: Mutex<bool>,
}
#[async_trait::async_trait]
impl PersistenceStore for EntryOnly {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let lose = {
            let mut armed = self.armed.lock().unwrap();
            let hit = *armed && envelope.event_type == PersistenceEventType::Intent;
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
    async fn complete(&self, id: &str, c: CompletionState) -> anyhow::Result<()> {
        self.inner.complete(id, c).await
    }
    async fn save_intervention(&self, id: &str, i: Intervention) -> anyhow::Result<()> {
        self.inner.save_intervention(id, i).await
    }
}

#[tokio::test]
async fn complete_on_old_version_leaves_the_trace_for_the_old_deployment() {
    let backing = InMemoryPersistenceStore::new();
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("drain-1"));
    bus.insert(PersistenceHandle::from_arc(Arc::new(EntryOnly {
        inner: backing.clone(),
        armed: Mutex::new(true),
    })));
    let first = orders("drain")
        .with_version("v1")
        .execute(1, &(), &mut bus)
        .await;
    assert!(matches!(first, ExecutionReport::BlockedBeforeEffect { .. }));
    let before = backing.load("drain-1").await.unwrap().unwrap();

    let mut registry = MigrationRegistry::new("drain");
    registry.register(SnapshotMigration {
        name: None,
        from_version: "v1".into(),
        to_version: "v2".into(),
        default_strategy: MigrationStrategy::CompleteOnOldVersion,
        node_mapping: Default::default(),
        payload_mapper: None,
    });
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("drain-1"));
    bus.insert(PersistenceHandle::from_store(backing.clone()));
    bus.insert(registry);
    let report = orders("drain")
        .with_version("v2")
        .execute(1, &(), &mut bus)
        .await;
    let result = match report {
        ExecutionReport::Unpersisted { result, .. }
        | ExecutionReport::NotRequested { result, .. }
        | ExecutionReport::Recorded { result, .. }
        | ExecutionReport::Unconfirmed { result, .. } => result,
        other => panic!("unexpected report {other:?}"),
    };
    match result {
        Outcome::Emit(signal, Some(payload)) => {
            assert_eq!(signal, "execution.resumption.complete_on_old_version");
            assert_eq!(payload["old_version"], "v1");
            assert_eq!(payload["current_version"], "v2");
        }
        other => panic!("unexpected outcome {other:?}"),
    }
    assert_eq!(backing.load("drain-1").await.unwrap().unwrap(), before);
}

struct Recorder(Arc<Mutex<Vec<serde_json::Value>>>);
impl SchemaMigrationMapper for Recorder {
    fn map_state(&self, old: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
        self.0.lock().unwrap().push(old.clone());
        Ok(old.clone())
    }
}

#[tokio::test]
async fn replay_mappers_see_the_payload_the_executor_would_pass() {
    let store = InMemoryPersistenceStore::new();
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("replay-1"));
    bus.insert(PersistenceHandle::from_store(store.clone()));
    let _ = orders("replay")
        .with_version("v1")
        .execute(1, &(), &mut bus)
        .await;

    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut registry = MigrationRegistry::new("replay");
    registry.register(SnapshotMigration {
        name: None,
        from_version: "v1".into(),
        to_version: "v2".into(),
        default_strategy: MigrationStrategy::ResumeFromStart,
        node_mapping: Default::default(),
        payload_mapper: Some(Arc::new(Recorder(seen.clone()))),
    });
    let recovered = replay_and_recover(&store, "replay-1", "v2", &registry)
        .await
        .unwrap();
    // 1 -> Reserve 2 -> Charge 20; the mapper sees 20, not {"Next": 20}.
    assert_eq!(*seen.lock().unwrap(), vec![serde_json::json!(20)]);
    assert_eq!(recovered.recovered_payload, Some(serde_json::json!(20)));

    // Without a migration the same checkpoint and shape come back.
    let same = replay_and_recover(&store, "replay-1", "v1", &registry)
        .await
        .unwrap();
    assert_eq!(same.recovered_payload, Some(serde_json::json!(20)));
}
