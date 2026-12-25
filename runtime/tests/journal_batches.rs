//! An execution's journal in as few writes as its guarantees allow: the entry
//! with the first intent, and the last result with the end of the trace.

use async_trait::async_trait;
use ranvier_core::cancellation::CancellationToken;
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::{
    InMemoryPersistenceStore, Intervention, PersistedTrace, PersistenceAutoComplete,
    PersistenceEnvelope, PersistenceEventType, PersistenceHandle, PersistenceStore,
    PersistenceTraceId, ResumeCursor,
};
use ranvier_runtime::{
    Axon, CompletionConfirmation, CompletionState, EffectBoundary, ExecutionReport,
    PersistenceOperation,
};
use std::sync::{Arc, Mutex};

/// Records every write. Without `batches` it is a store written before
/// `append_batch` existed.
#[derive(Clone, Default)]
struct Recorder {
    inner: InMemoryPersistenceStore,
    batches: bool,
    /// The write (from one) whose acknowledgement is lost.
    lose_ack: Option<usize>,
    writes: Arc<Mutex<Vec<String>>>,
}

impl Recorder {
    fn batching() -> Self {
        Self {
            batches: true,
            ..Self::default()
        }
    }

    fn wrote(&self, write: String) -> anyhow::Result<()> {
        let mut writes = self.writes.lock().unwrap();
        writes.push(write);
        anyhow::ensure!(self.lose_ack != Some(writes.len()), "acknowledgement lost");
        Ok(())
    }

    fn writes(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }

    async fn trace(&self) -> PersistedTrace {
        self.inner.load("trace").await.unwrap().unwrap()
    }

    async fn run<Out>(
        &self,
        axon: &Axon<u32, Out, String>,
        auto_complete: bool,
    ) -> ExecutionReport<Outcome<Out, String>>
    where
        Out: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
    {
        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_store(self.clone()));
        bus.insert(PersistenceTraceId::new("trace"));
        bus.insert(PersistenceAutoComplete(auto_complete));
        axon.execute(1, &(), &mut bus).await
    }
}

#[async_trait]
impl PersistenceStore for Recorder {
    async fn append(&self, event: PersistenceEnvelope) -> anyhow::Result<()> {
        let write = format!("{:?}", event.event_type);
        self.inner.append(event).await?;
        self.wrote(write)
    }
    async fn load(&self, trace_id: &str) -> anyhow::Result<Option<PersistedTrace>> {
        self.inner.load(trace_id).await
    }
    async fn resume(&self, trace_id: &str, step: u64) -> anyhow::Result<ResumeCursor> {
        self.inner.resume(trace_id, step).await
    }
    async fn complete(&self, trace_id: &str, completion: CompletionState) -> anyhow::Result<()> {
        let write = format!("{completion:?}");
        self.inner.complete(trace_id, completion).await?;
        self.wrote(write)
    }
    async fn save_intervention(
        &self,
        trace_id: &str,
        intervention: Intervention,
    ) -> anyhow::Result<()> {
        self.inner.save_intervention(trace_id, intervention).await
    }
    fn supports_append_batch(&self) -> bool {
        self.batches
    }
    async fn append_batch(
        &self,
        events: Vec<PersistenceEnvelope>,
        completion: Option<CompletionState>,
    ) -> anyhow::Result<()> {
        assert!(self.batches, "a store without batches must not be asked");
        let write = events
            .iter()
            .map(|event| format!("{:?}", event.event_type))
            .chain(completion.iter().map(|state| format!("{state:?}")))
            .collect::<Vec<_>>()
            .join("+");
        self.inner.append_batch(events, completion).await?;
        self.wrote(write)
    }
}

/// Adds one, after noting which events of the trace are stored at that time.
#[derive(Clone)]
struct AddOne(Recorder, Arc<Mutex<Vec<Vec<PersistenceEventType>>>>);

impl AddOne {
    fn new(store: &Recorder) -> Self {
        Self(store.clone(), Arc::default())
    }
    fn seen(&self) -> Vec<Vec<PersistenceEventType>> {
        self.1.lock().unwrap().clone()
    }
}

#[async_trait]
impl Transition<u32, u32> for AddOne {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        let stored = self.0.trace().await.events;
        self.1
            .lock()
            .unwrap()
            .push(stored.iter().map(|event| event.event_type).collect());
        Outcome::next(input + 1)
    }
}

#[derive(Clone)]
struct Refuse;

#[async_trait]
impl Transition<u32, u32> for Refuse {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::fault("refused".to_string())
    }
}

/// What a trace says, without the times and the node ids of one build.
fn content(trace: &PersistedTrace) -> Vec<(u64, u64, PersistenceEventType, String, String)> {
    trace
        .events
        .iter()
        .map(|event| {
            (
                event.event_sequence,
                event.step,
                event.event_type,
                event.outcome_kind.clone(),
                format!("{:?}", event.payload),
            )
        })
        .collect()
}

#[tokio::test]
async fn one_step_is_stored_in_two_writes() {
    use PersistenceEventType::{Enter, Intent};
    let store = Recorder::batching();
    let step = AddOne::new(&store);
    let axon = Axon::<u32, u32, String>::new("one").then(step.clone());
    let report = store.run(&axon, true).await;
    assert!(matches!(
        report,
        ExecutionReport::Recorded {
            result: Outcome::Next(2),
            completion: CompletionConfirmation::Confirmed,
            ..
        }
    ));
    assert_eq!(store.writes(), ["Enter+Intent", "Result+Terminal+Success"]);
    // The intent was stored before the effect started.
    assert_eq!(step.seen(), [vec![Enter, Intent]]);
}

#[tokio::test]
async fn the_trace_is_the_same_with_and_without_batches() {
    let mut traces = Vec::new();
    for batches in [true, false] {
        let store = Recorder {
            batches,
            ..Recorder::default()
        };
        let axon = Axon::<u32, u32, String>::new("three")
            .then(AddOne::new(&store))
            .then(AddOne::new(&store))
            .then(AddOne::new(&store));
        let report = store.run(&axon, true).await;
        assert!(matches!(report, ExecutionReport::Recorded { .. }));
        let trace = store.trace().await;
        assert_eq!(trace.completion, Some(CompletionState::Success));
        traces.push((content(&trace), store.writes()));
    }
    assert_eq!(traces[0].0, traces[1].0);
    // Between two steps the result is stored on its own, directly.
    assert_eq!(
        traces[0].1,
        [
            "Enter+Intent",
            "Result",
            "Intent",
            "Result",
            "Intent",
            "Result+Terminal+Success"
        ]
    );
    assert_eq!(traces[1].1.len(), 9);
}

#[tokio::test]
async fn a_fault_is_stored_before_anything_follows_it() {
    let store = Recorder::batching();
    let axon = Axon::<u32, u32, String>::new("fault").then(Refuse);
    let report = store.run(&axon, true).await;
    assert!(matches!(
        report,
        ExecutionReport::Recorded {
            result: Outcome::Fault(_),
            ..
        }
    ));
    assert_eq!(store.writes(), ["Enter+Intent", "Result", "Terminal+Fault"]);
}

#[tokio::test]
async fn without_auto_complete_the_trace_stays_open() {
    let store = Recorder::batching();
    let axon = Axon::<u32, u32, String>::new("open").then(AddOne::new(&store));
    let report = store.run(&axon, false).await;
    assert!(matches!(
        report,
        ExecutionReport::Recorded {
            completion: CompletionConfirmation::NotRequested,
            ..
        }
    ));
    assert_eq!(store.writes(), ["Enter+Intent", "Result+Terminal"]);
    assert_eq!(store.trace().await.completion, None);
}

#[tokio::test]
async fn a_lost_acknowledgement_is_reported_for_the_whole_write() {
    let first = Recorder {
        lose_ack: Some(1),
        ..Recorder::batching()
    };
    let step = AddOne::new(&first);
    let axon = Axon::<u32, u32, String>::new("lost").then(step.clone());
    let report = first.run(&axon, true).await;
    assert!(
        matches!(
            report,
            ExecutionReport::BlockedBeforeEffect {
                operation: PersistenceOperation::Intent,
                effect: EffectBoundary::NotInvoked,
                ..
            }
        ),
        "{report:?}"
    );
    assert!(step.seen().is_empty());
    assert_eq!(first.writes(), ["Enter+Intent"]);

    let last = Recorder {
        lose_ack: Some(2),
        ..Recorder::batching()
    };
    let axon = Axon::<u32, u32, String>::new("lost").then(AddOne::new(&last));
    let report = last.run(&axon, true).await;
    assert!(
        matches!(
            report,
            ExecutionReport::Unconfirmed {
                result: Outcome::Next(2),
                operation: PersistenceOperation::Result,
                effect: EffectBoundary::MayHaveRun,
                ..
            }
        ),
        "{report:?}"
    );
    // The store did apply it: a second run finds the finished trace.
    assert_eq!(
        last.trace().await.completion,
        Some(CompletionState::Success)
    );
}

/// Its value cannot be stored: no event of the last write may get lost.
#[derive(Clone, Copy, serde::Deserialize)]
struct Unstorable;

impl serde::Serialize for Unstorable {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("not storable"))
    }
}

#[tokio::test]
async fn an_entry_without_an_effect_is_still_stored() {
    let store = Recorder::batching();
    // The input of the first step cannot be encoded, so no intent is written.
    let axon = Axon::<Unstorable, Unstorable, String>::new("unstorable")
        .then_fn("never", |input: Unstorable, _: &mut Bus| {
            Outcome::next(input)
        });
    let mut bus = Bus::new();
    bus.insert(PersistenceHandle::from_store(store.clone()));
    bus.insert(PersistenceTraceId::new("trace"));
    let report = axon.execute(Unstorable, &(), &mut bus).await;
    assert!(matches!(
        report,
        ExecutionReport::BlockedBeforeEffect {
            operation: PersistenceOperation::Intent,
            ..
        }
    ));
    assert_eq!(store.writes(), ["Enter"]);
}

#[derive(Clone)]
struct CancelThenWait(CancellationToken);

#[async_trait]
impl Transition<u32, u32> for CancelThenWait {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        let _ = self
            .0
            .cancel(ranvier_core::cancellation::CancellationReason::Explicit);
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_cancelled_effect_leaves_its_intent_open() {
    for batches in [true, false] {
        let store = Recorder {
            batches,
            ..Recorder::default()
        };
        let token = CancellationToken::new();
        let axon = Axon::<u32, u32, String>::new("cancelled").then(CancelThenWait(token.clone()));
        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_store(store.clone()));
        bus.insert(PersistenceTraceId::new("trace"));
        let report = axon.execute_cancellable(1, &(), &mut bus, token).await;
        assert!(
            matches!(
                report,
                ExecutionReport::Unconfirmed {
                    operation: PersistenceOperation::PendingIntent,
                    effect: EffectBoundary::MayHaveRun,
                    ..
                }
            ),
            "{report:?}"
        );
        assert_eq!(store.writes().join("+"), "Enter+Intent");
    }
}

#[tokio::test]
async fn parallel_branches_and_their_join_are_recorded() {
    use ranvier_runtime::ParallelStrategy::AllMustSucceed;
    use std::sync::Arc as Shared;
    for batches in [true, false] {
        let store = Recorder {
            batches,
            ..Recorder::default()
        };
        let axon = Axon::<u32, u32, String>::new("parallel")
            .parallel(
                vec![
                    Shared::new(AddOne::new(&store)),
                    Shared::new(AddOne::new(&store)),
                ],
                AllMustSucceed,
            )
            .then(AddOne::new(&store));
        let report = store.run(&axon, true).await;
        assert!(
            matches!(
                report,
                ExecutionReport::Recorded {
                    result: Outcome::Next(3),
                    completion: CompletionConfirmation::Confirmed,
                    ..
                }
            ),
            "{report:?}"
        );
        let trace = store.trace().await;
        assert_eq!(trace.completion, Some(CompletionState::Success));
        if batches {
            assert_eq!(
                store.writes(),
                [
                    "Enter+Intent",
                    "Intent",
                    "Result",
                    "Result",
                    "Checkpoint",
                    "Intent",
                    "Result+Terminal+Success"
                ]
            );
        }
    }
}
