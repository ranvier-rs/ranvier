//! The defects and the ways around them that `docs/KNOWN_ISSUES.md` describes.
//! 0.59 is not fixed any more, so these tests hold the page to what it says:
//! they pass because the defects are there.

use async_trait::async_trait;
use futures_util::FutureExt;
use ranvier_core::cancellation::{CancellationReason, CancellationToken};
use ranvier_core::prelude::*;
use ranvier_core::saga::SagaPolicy;
use ranvier_core::schematic::{MigrationRegistry, MigrationStrategy, SnapshotMigration};
use ranvier_runtime::diagnosis::{DiagnosisOptions, NextActionKind, StepState, diagnose};
use ranvier_runtime::persistence::*;
use ranvier_runtime::{
    Axon, ExecutionReport, ParallelStrategy, PersistenceOperation, SagaRollbackOutcome,
};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Calls = Arc<Mutex<Vec<&'static str>>>;
type Flow = Axon<u32, u32, String>;

#[derive(Clone, Copy)]
enum Does {
    Succeed,
    Fail,
    Panic,
    PanicCaughtAsFault,
    PanicCaughtAsUnknown,
}

#[derive(Clone)]
struct Step(&'static str, Does, Calls);

async fn call_provider(does: Does) -> u32 {
    match does {
        Does::Succeed | Does::Fail => 1,
        _ => panic!("after the effect"),
    }
}

#[async_trait]
impl Transition<u32, u32> for Step {
    type Error = String;
    type Resources = ();
    fn label(&self) -> String {
        self.0.to_string()
    }
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        self.2.lock().unwrap().push(self.0);
        let effect = call_provider(self.1);
        match self.1 {
            Does::Succeed => Outcome::next(input + effect.await),
            Does::Fail => Outcome::fault("refused".to_string()),
            Does::Panic => Outcome::next(effect.await),
            Does::PanicCaughtAsFault => match AssertUnwindSafe(effect).catch_unwind().await {
                Ok(value) => Outcome::next(value),
                Err(_) => Outcome::fault("panicked".to_string()),
            },
            Does::PanicCaughtAsUnknown => match AssertUnwindSafe(effect).catch_unwind().await {
                Ok(value) => Outcome::next(value),
                Err(_) => Outcome::effect_unknown(),
            },
        }
    }
}

#[derive(Clone)]
struct Undo(&'static str, Calls);

#[async_trait]
impl Transition<u32, ()> for Undo {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<(), String> {
        self.1.lock().unwrap().push(self.0);
        Outcome::next(())
    }
}

/// The compensation never comes back.
#[derive(Clone)]
struct HangingUndo;

#[async_trait]
impl Transition<u32, ()> for HangingUndo {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<(), String> {
        std::future::pending().await
    }
}

/// The external compensation that works.
struct Hook(Calls);

#[async_trait]
impl CompensationHook for Hook {
    async fn compensate(&self, _: CompensationContext) -> anyhow::Result<()> {
        self.0.lock().unwrap().push("hook");
        Ok(())
    }
}

/// The external compensation whose answer is lost.
struct FailingHook;

#[async_trait]
impl CompensationHook for FailingHook {
    async fn compensate(&self, _: CompensationContext) -> anyhow::Result<()> {
        anyhow::bail!("no answer")
    }
}

fn flow() -> Flow {
    Flow::new("order").with_saga_policy(SagaPolicy::Enabled)
}

fn bus(store: &InMemoryPersistenceStore) -> Bus {
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("order-1"));
    bus.insert(PersistenceHandle::from_store(store.clone()));
    bus
}

async fn trace(store: &InMemoryPersistenceStore) -> PersistedTrace {
    store.load("order-1").await.unwrap().unwrap()
}

fn take(calls: &Calls) -> Vec<&'static str> {
    std::mem::take(&mut calls.lock().unwrap())
}

#[tokio::test]
async fn a_panic_undoes_the_steps_before_it_unless_the_step_reports_an_unknown_effect() {
    for (does, expected) in [
        (Does::Panic, vec!["reserve", "charge", "release", "hook"]),
        // Catching the panic is not enough: a fault undoes them as well.
        (
            Does::PanicCaughtAsFault,
            vec!["reserve", "charge", "release", "hook"],
        ),
        (Does::PanicCaughtAsUnknown, vec!["reserve", "charge"]),
    ] {
        let calls = Calls::default();
        let store = InMemoryPersistenceStore::new();
        let axon = flow()
            .then_compensated(
                Step("reserve", Does::Succeed, calls.clone()),
                Undo("release", calls.clone()),
            )
            .then(Step("charge", does, calls.clone()));
        let mut bus = bus(&store);
        bus.insert(CompensationHandle::from_hook(Hook(calls.clone())));
        let report = axon.execute(1, &(), &mut bus).await;
        assert_eq!(take(&calls), expected, "{report:?}");
        if matches!(does, Does::Panic) {
            assert!(
                matches!(report, ExecutionReport::Unconfirmed { .. }),
                "{report:?}"
            );
            assert_eq!(trace(&store).await.completion, None);
        }
        if matches!(does, Does::PanicCaughtAsUnknown) {
            assert!(
                matches!(
                    report,
                    ExecutionReport::Unconfirmed {
                        operation: PersistenceOperation::Result,
                        ..
                    }
                ),
                "{report:?}"
            );
            let diagnosis = diagnose(
                &trace(&store).await,
                axon.schematic(),
                &DiagnosisOptions::default(),
            );
            assert_eq!(diagnosis.next[0].action, NextActionKind::ConfirmExternal);
            assert_eq!(diagnosis.next[0].step, Some(3));
        }
    }
}

/// An error that cannot be read from a string, and steps that end with it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Refusal {
    code: u32,
}

#[derive(Clone)]
struct Reserve(Calls);
#[derive(Clone)]
struct Panics;

#[async_trait]
impl Transition<u32, u32> for Reserve {
    type Error = Refusal;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, Refusal> {
        Outcome::next(input)
    }
}

#[async_trait]
impl Transition<u32, ()> for Reserve {
    type Error = Refusal;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<(), Refusal> {
        self.0.lock().unwrap().push("release");
        Outcome::next(())
    }
}

#[async_trait]
impl Transition<u32, u32> for Panics {
    type Error = Refusal;
    type Resources = ();
    async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<u32, Refusal> {
        panic!("after the effect")
    }
}

#[tokio::test]
async fn a_panic_undoes_nothing_if_the_error_type_is_not_read_from_a_string() {
    let calls = Calls::default();
    let report = Axon::<u32, u32, Refusal>::new("order")
        .with_saga_policy(SagaPolicy::Enabled)
        .then_compensated(Reserve(calls.clone()), Reserve(calls.clone()))
        .then(Panics)
        .execute(1, &(), &mut bus(&InMemoryPersistenceStore::new()))
        .await;
    assert!(take(&calls).is_empty(), "{report:?}");
}

#[tokio::test]
async fn a_diagnosis_names_a_wrong_step_for_an_open_external_compensation() {
    let calls = Calls::default();
    let axon = Flow::new("order")
        .then(Step("charge", Does::Fail, calls.clone()))
        .then(Step("ship", Does::Succeed, calls.clone()));
    let mut options = DiagnosisOptions::default();
    options.rerun_safe.insert("ship".to_string());

    for cancelled in [true, false] {
        let store = InMemoryPersistenceStore::new();
        let mut bus = bus(&store);
        bus.insert(CompensationHandle::from_hook(FailingHook));
        if cancelled {
            let token = CancellationToken::new();
            token.cancel(CancellationReason::Explicit);
            let _ = axon.execute_cancellable(1, &(), &mut bus, token).await;
            assert!(take(&calls).is_empty());
        } else {
            let _ = axon.execute(1, &(), &mut bus).await;
            assert_eq!(take(&calls), ["charge"]);
        }

        let trace = trace(&store).await;
        let diagnosis = diagnose(&trace, axon.schematic(), &options);
        assert_eq!(diagnosis.next[0].action, NextActionKind::ConfirmExternal);
        if cancelled {
            // `ship` never started, and is named as the open and repeatable step.
            assert_eq!(diagnosis.next[0].step, Some(2));
            assert_eq!(diagnosis.next[0].rerun_safe, Some(true));
            assert_eq!(diagnosis.steps[1].label.as_deref(), Some("ship"));
            assert_eq!(diagnosis.steps[1].state, StepState::Interrupted);
        } else {
            // The workflow has two steps.
            assert_eq!(diagnosis.steps.len(), 2);
            assert_eq!(diagnosis.next[0].step, Some(4));
        }

        // The journal has it right.
        let last = trace.events.last().unwrap();
        assert_eq!(last.event_type, PersistenceEventType::Intent);
        assert_eq!(last.node_id.as_deref(), Some("external-compensation"));
    }
}

#[tokio::test]
async fn compensate_with_never_runs_and_then_compensated_does() {
    let calls = Calls::default();
    let fail = || Step("charge", Does::Fail, calls.clone());
    let reserve = || Step("reserve", Does::Succeed, calls.clone());
    let release = || Undo("release", calls.clone());

    let attached = flow()
        .then(reserve())
        .compensate_with(release())
        .then(fail());
    let _ = attached
        .execute(1, &(), &mut bus(&InMemoryPersistenceStore::new()))
        .await;
    assert_eq!(take(&calls), ["reserve", "charge"]);

    let compensated = flow().then_compensated(reserve(), release()).then(fail());
    let report = compensated
        .execute(1, &(), &mut bus(&InMemoryPersistenceStore::new()))
        .await;
    assert_eq!(take(&calls), ["reserve", "charge", "release"]);
    assert!(report.cleanup().unwrap().is_complete(), "{report:?}");

    // With a step that has nothing to undo, the same success looks incomplete.
    let mixed = flow()
        .then_compensated(reserve(), release())
        .then(Step("mail", Does::Succeed, calls.clone()))
        .then(fail());
    let report = mixed
        .execute(1, &(), &mut bus(&InMemoryPersistenceStore::new()))
        .await;
    assert_eq!(take(&calls), ["reserve", "mail", "charge", "release"]);
    let cleanup = report.cleanup().unwrap();
    assert!(!cleanup.is_complete());
    let of_mail = cleanup
        .steps
        .iter()
        .filter(|step| step.outcome == SagaRollbackOutcome::MissingHandler);
    assert_eq!(of_mail.count(), 1, "{cleanup:?}");
}

#[tokio::test]
async fn steps_of_a_parallel_section_are_not_undone() {
    let calls = Calls::default();
    let branch = |name| -> Arc<
        dyn Transition<u32, u32, Resources = (), Error = String> + Send + Sync,
    > { Arc::new(Step(name, Does::Succeed, calls.clone())) };
    let store = InMemoryPersistenceStore::new();
    let report = flow()
        .then_compensated(
            Step("reserve", Does::Succeed, calls.clone()),
            Undo("release", calls.clone()),
        )
        .parallel(vec![branch("mail")], ParallelStrategy::AllMustSucceed)
        .then(Step("charge", Does::Fail, calls.clone()))
        .execute(1, &(), &mut bus(&store))
        .await;
    assert_eq!(take(&calls), ["reserve", "mail", "charge", "release"]);
    let undone = report.cleanup().unwrap().steps.len();
    assert_eq!(undone, 1, "nothing tells that `mail` stands: {report:?}");
}

#[tokio::test(start_paused = true)]
async fn a_compensation_cut_off_by_the_budget_is_recorded_as_finished() {
    let calls = Calls::default();
    let store = InMemoryPersistenceStore::new();
    let mut bus = bus(&store);
    bus.insert(CleanupBudget(Duration::from_secs(1)));
    let report = flow()
        .then_compensated(
            Step("reserve", Does::Succeed, calls.clone()),
            Undo("release", calls.clone()),
        )
        .then_compensated(Step("charge", Does::Fail, calls.clone()), HangingUndo)
        .execute(1, &(), &mut bus)
        .await;
    // `release` was due and did not run.
    assert_eq!(take(&calls), ["reserve", "charge"]);
    let trace = trace(&store).await;
    assert_eq!(trace.completion, Some(CompletionState::Fault));
    // What the page tells to look for.
    assert!(
        report
            .cleanup()
            .unwrap()
            .steps
            .iter()
            .any(|step| step.outcome == SagaRollbackOutcome::InProgress),
        "{report:?}"
    );
    assert!(
        trace
            .events
            .iter()
            .any(|event| event.outcome_kind == "CompensationIncomplete")
    );
}

#[tokio::test]
async fn an_execution_moved_to_another_version_does_not_undo_its_earlier_steps() {
    for moved in [false, true] {
        let calls = Calls::default();
        let store = InMemoryPersistenceStore::new();
        let build = |version: &str| {
            flow()
                .with_version(version)
                .then_compensated(
                    Step("reserve", Does::Succeed, calls.clone()),
                    Undo("release", calls.clone()),
                )
                .then(Step("charge", Does::Fail, calls.clone()))
        };
        let (old, new) = (build("v1"), build(if moved { "v2" } else { "v1" }));

        // The old version stopped behind `reserve`.
        let whole = InMemoryPersistenceStore::new();
        let _ = old.execute(1, &(), &mut bus(&whole)).await;
        for event in trace(&whole).await.events.into_iter().take(3) {
            store.append(event).await.unwrap();
        }
        assert_eq!(trace(&store).await.events[2].outcome_kind, "Next");
        take(&calls);

        let mut bus = bus(&store);
        if moved {
            let mut registry = MigrationRegistry::new("order");
            registry.register(SnapshotMigration {
                name: None,
                from_version: "v1".to_string(),
                to_version: "v2".to_string(),
                default_strategy: MigrationStrategy::Fail,
                node_mapping: [(
                    old.schematic().nodes[1].id.clone(),
                    MigrationStrategy::MigrateActiveNode {
                        old_node_id: old.schematic().nodes[1].id.clone(),
                        new_node_id: new.schematic().nodes[3].id.clone(),
                    },
                )]
                .into(),
                payload_mapper: None,
            });
            bus.insert(registry);
        }
        let report = new.execute(1, &(), &mut bus).await;
        let expected: &[_] = if moved {
            &["charge"]
        } else {
            &["charge", "release"]
        };
        assert_eq!(take(&calls), expected, "{report:?}");
    }
}

#[tokio::test]
async fn a_jump_to_an_unknown_node_is_dropped_and_the_execution_goes_on() {
    let calls = Calls::default();
    let store = InMemoryPersistenceStore::new();
    let axon = Flow::new("order")
        .then(Step("reserve", Does::Succeed, calls.clone()))
        .then(Step("charge", Does::Succeed, calls.clone()));
    let whole = InMemoryPersistenceStore::new();
    let _ = axon.execute(1, &(), &mut bus(&whole)).await;
    for event in trace(&whole).await.events.into_iter().take(3) {
        store.append(event).await.unwrap();
    }
    take(&calls);
    store
        .save_intervention(
            "order-1",
            Intervention {
                target_node: "no-such-node".to_string(),
                payload_override: None,
                timestamp_ms: 1,
                expected_event_sequence: 3,
                operator: None,
            },
        )
        .await
        .unwrap();
    let report = axon.execute(1, &(), &mut bus(&store)).await;
    assert!(
        matches!(report, ExecutionReport::Recorded { .. }),
        "{report:?}"
    );
    assert_eq!(take(&calls), ["charge"]);
}
