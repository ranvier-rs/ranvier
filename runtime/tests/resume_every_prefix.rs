//! Every shape of Axon, stopped behind every event of its journal and run
//! again: a step whose result is recorded never runs a second time, and the
//! execution either ends with the result of an uninterrupted one or stops.

use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_runtime::persistence::{
    InMemoryPersistenceStore, Intervention, PersistenceEventType, PersistenceHandle,
    PersistenceStore, PersistenceTraceId,
};
use ranvier_runtime::retry::RetryPolicy;
use ranvier_runtime::{Axon, ExecutionReport, ParallelStrategy, PersistenceOperation};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Calls = Arc<Mutex<Vec<&'static str>>>;
type Flow = Axon<u32, u32, String>;

/// Adds one, or ends the execution with the given outcome.
#[derive(Clone)]
struct Step(&'static str, Calls, Option<Outcome<u32, String>>);

#[async_trait]
impl Transition<u32, u32> for Step {
    type Error = String;
    type Resources = ();
    fn label(&self) -> String {
        self.0.to_string()
    }
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        self.1.lock().unwrap().push(self.0);
        self.2.clone().unwrap_or(Outcome::Next(input + 1))
    }
}

/// Undoes the step that ran with the given input.
#[derive(Clone)]
struct Undo(&'static str, u32, Calls);

#[async_trait]
impl Transition<u32, ()> for Undo {
    type Error = String;
    type Resources = ();
    fn label(&self) -> String {
        self.0.to_string()
    }
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<(), String> {
        assert_eq!(input, self.1);
        self.2.lock().unwrap().push(self.0);
        Outcome::Next(())
    }
}

fn undo(name: &'static str, input: u32, calls: &Calls) -> Undo {
    Undo(name, input, calls.clone())
}

fn step(name: &'static str, calls: &Calls) -> Step {
    Step(name, calls.clone(), None)
}

fn both(
    left: &'static str,
    right: &'static str,
    calls: &Calls,
) -> Vec<Arc<dyn Transition<u32, u32, Resources = (), Error = String> + Send + Sync>> {
    vec![Arc::new(step(left, calls)), Arc::new(step(right, calls))]
}

async fn run(
    build: fn(&Calls) -> Flow,
    store: &InMemoryPersistenceStore,
) -> (ExecutionReport<Outcome<u32, String>>, Vec<&'static str>) {
    let calls = Calls::default();
    let mut bus = Bus::new();
    bus.insert(PersistenceHandle::from_store(store.clone()));
    bus.insert(PersistenceTraceId::new("trace"));
    let report = build(&calls).execute(1, &(), &mut bus).await;
    let calls = calls.lock().unwrap().clone();
    (report, calls)
}

fn recorded(report: &ExecutionReport<Outcome<u32, String>>) -> Option<String> {
    match report {
        ExecutionReport::Recorded { result, .. } => Some(format!("{result:?}")),
        _ => None,
    }
}

/// Stops `build` behind each of its events in turn and runs it again. Returns
/// the places at which the trace is left for an operator.
async fn check(shape: &str, build: fn(&Calls) -> Flow) -> Vec<(usize, PersistenceOperation)> {
    let store = InMemoryPersistenceStore::new();
    let (report, all_calls) = run(build, &store).await;
    let expected = recorded(&report).unwrap_or_else(|| panic!("{shape}: {report:?}"));
    let events = store.load("trace").await.unwrap().unwrap().events;
    let nodes = build(&Calls::default()).into_schematic().nodes;

    let mut stopped = Vec::new();
    for stored in 1..=events.len() {
        let store = InMemoryPersistenceStore::new();
        for event in &events[..stored] {
            store.append(event.clone()).await.unwrap();
        }
        let done: Vec<_> = events[..stored]
            .iter()
            .filter(|event| event.event_type == PersistenceEventType::Result)
            .map(|event| {
                let node = nodes.iter().find(|n| Some(&n.id) == event.node_id.as_ref());
                node.unwrap().label.clone()
            })
            .collect();
        let (report, calls) = run(build, &store).await;
        let place = format!("{shape}, stopped behind event {stored}: {calls:?} {report:?}");
        match report {
            ExecutionReport::BlockedBeforeEffect { operation, .. } => {
                assert!(calls.is_empty(), "{place}");
                let after = store.load("trace").await.unwrap().unwrap();
                assert_eq!(after.events.len(), stored, "{place}");
                stopped.push((stored, operation));
            }
            _ => {
                assert_eq!(recorded(&report), Some(expected.clone()), "{place}");
                let rest: Vec<_> = all_calls
                    .iter()
                    .filter(|name| !done.contains(&name.to_string()))
                    .copied()
                    .collect();
                assert_eq!(calls, rest, "{place}");
            }
        }
    }
    stopped
}

use PersistenceOperation::{PendingIntent, RecoveryPayload, Terminal};

#[tokio::test]
async fn steps_in_a_row() {
    let stopped = check("linear", |calls| {
        Axon::new("linear")
            .then(step("a", calls))
            .then_with_retry(step("b", calls), RetryPolicy::fixed(2, Duration::ZERO))
            .then_with_timeout(step("c", calls), Duration::from_secs(60), || "late".into())
            .then(step("d", calls))
    })
    .await;
    assert_eq!(
        stopped,
        [
            (2, PendingIntent),
            (4, PendingIntent),
            (6, PendingIntent),
            (8, PendingIntent),
            (10, Terminal)
        ]
    );
}

#[tokio::test]
async fn compensated_steps() {
    let stopped = check("compensated", |calls| {
        Axon::new("compensated")
            .then_compensated(step("a", calls), undo("undo a", 1, calls))
            .then(step("b", calls))
            .compensate_with(undo("undo b", 2, calls))
            .then_compensated(step("c", calls), undo("undo c", 3, calls))
    })
    .await;
    assert_eq!(
        stopped,
        [
            (2, PendingIntent),
            (4, PendingIntent),
            (6, PendingIntent),
            (8, Terminal)
        ]
    );
}

/// A fault behind the place the execution continued at undoes every completed
/// step, whichever run completed it.
#[tokio::test]
async fn a_saga_that_fails_after_it_was_continued() {
    let stopped = check("saga", |calls| {
        let failing = Step("d", calls.clone(), Some(Outcome::Fault("no".into())));
        Axon::new("saga")
            .with_saga_policy(SagaPolicy::Enabled)
            .then_compensated(step("a", calls), undo("undo a", 1, calls))
            .parallel(both("x", "y", calls), ParallelStrategy::AllMustSucceed)
            .then(step("b", calls))
            .compensate_with(undo("undo b", 3, calls))
            .then_compensated(step("c", calls), undo("undo c", 4, calls))
            .then(failing)
    })
    .await;
    // From the fault on, the rollback decides: nothing continues by itself.
    let continued: Vec<_> = (1..=14)
        .filter(|event| stopped.iter().all(|(stored, _)| stored != event))
        .collect();
    assert_eq!(continued, [1, 3, 8, 10, 12]);
}

/// An operator's jump reaches a parallel section with its own input, and
/// nothing runs for a node at which no step takes over.
#[tokio::test]
async fn a_jump_to_a_parallel_section() {
    let build = |calls: &Calls| -> Flow {
        Axon::new("jump")
            .then_compensated(step("a", calls), undo("undo a", 1, calls))
            .parallel(both("b", "c", calls), ParallelStrategy::AllMustSucceed)
            .parallel(both("d", "e", calls), ParallelStrategy::AllMustSucceed)
    };
    for (node, expected) in [
        (3, Some(vec!["b", "c", "d", "e"])),
        (7, Some(vec!["d", "e"])),
        (2, None),
        (4, None),
        (6, None),
    ] {
        let store = InMemoryPersistenceStore::new();
        let (_, _) = run(build, &store).await;
        let events = store.load("trace").await.unwrap().unwrap().events;
        let store = InMemoryPersistenceStore::new();
        for event in &events[..3] {
            store.append(event.clone()).await.unwrap();
        }
        let schematic = build(&Calls::default()).schematic;
        let target = schematic.nodes[node].id.clone();
        store
            .save_intervention(
                "trace",
                Intervention {
                    target_node: target,
                    payload_override: Some(serde_json::json!(40)),
                    timestamp_ms: 0,
                    expected_event_sequence: 3,
                    operator: None,
                },
            )
            .await
            .unwrap();
        let (report, calls) = run(build, &store).await;
        match expected {
            Some(expected) => assert_eq!(calls, expected, "{node}: {report:?}"),
            None => assert!(calls.is_empty(), "{node}: {calls:?} {report:?}"),
        }
    }
}

#[tokio::test]
async fn a_branch_marker() {
    let stopped = check("branch", |calls| {
        Axon::new("branch")
            .then(step("a", calls))
            .branch("other", "Other")
            .then(step("b", calls))
            .branch("end", "End")
    })
    .await;
    assert_eq!(
        stopped,
        [(2, PendingIntent), (4, PendingIntent), (6, Terminal)]
    );
}

#[tokio::test]
async fn parallel_sections() {
    let stopped = check("parallel", |calls| {
        Axon::new("parallel")
            .then(step("a", calls))
            .parallel(both("b", "c", calls), ParallelStrategy::AllMustSucceed)
            .then(step("d", calls))
            .parallel(both("e", "f", calls), ParallelStrategy::AnyCanFail)
    })
    .await;
    // Behind the last branch result the join is not recorded: the trace is
    // left for reconciliation, not run again.
    assert_eq!(
        stopped,
        [
            (2, PendingIntent),
            (4, PendingIntent),
            (5, PendingIntent),
            (6, PendingIntent),
            (7, RecoveryPayload),
            (9, PendingIntent),
            (11, PendingIntent),
            (12, PendingIntent),
            (13, PendingIntent),
            (14, RecoveryPayload),
            (16, Terminal),
        ]
    );
}

#[tokio::test]
async fn a_parallel_section_first() {
    check("parallel first", |calls| {
        Axon::new("parallel first")
            .parallel(both("a", "b", calls), ParallelStrategy::AllMustSucceed)
            .then(step("c", calls))
    })
    .await;
}

#[tokio::test]
async fn a_step_that_ends_the_execution() {
    for build in [
        (|calls| ending(calls, Outcome::Fault("no".into()))) as fn(&Calls) -> Flow,
        |calls| {
            ending(
                calls,
                Outcome::Branch("other".into(), Some(serde_json::json!(7))),
            )
        },
        |calls| {
            ending(
                calls,
                Outcome::Emit("done".into(), Some(serde_json::json!(7))),
            )
        },
    ] {
        check("ending", build).await;
    }
}

/// The last step accepts any recorded value, so only the recorded outcome
/// tells that it must not run.
fn ending(calls: &Calls, outcome: Outcome<u32, String>) -> Flow {
    #[derive(Clone)]
    struct Any(Calls);
    #[async_trait]
    impl Transition<serde_json::Value, u32> for Any {
        type Error = String;
        type Resources = ();
        fn label(&self) -> String {
            "any".into()
        }
        async fn run(&self, _: serde_json::Value, _: &(), _: &mut Bus) -> Outcome<u32, String> {
            self.0.lock().unwrap().push("any");
            Outcome::Next(0)
        }
    }
    #[derive(Clone)]
    struct End(Calls, Outcome<serde_json::Value, String>);
    #[async_trait]
    impl Transition<u32, serde_json::Value> for End {
        type Error = String;
        type Resources = ();
        fn label(&self) -> String {
            "end".into()
        }
        async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<serde_json::Value, String> {
            self.0.lock().unwrap().push("end");
            self.1.clone()
        }
    }
    Axon::new("ending")
        .then(step("a", calls))
        .then(End(calls.clone(), outcome.map(serde_json::Value::from)))
        .then(Any(calls.clone()))
}
