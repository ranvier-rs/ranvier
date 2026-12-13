//! M435 U5 (O1): `Circuit` span attributes, per-run traceparents in `Enter`
//! events, links to earlier runs, and the metric events for unconfirmed writes.

use ranvier_core::{Bus, Outcome, Transition};
use ranvier_runtime::persistence::*;
use ranvier_runtime::trace_context::{
    EFFECT_UNCONFIRMED, METRIC_EVENT_TARGET, PERSISTENCE_WRITE_UNCONFIRMED,
};
use ranvier_runtime::{Axon, ExecutionReport, TraceContextHandle, TraceContextProvider};
use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tracing_subscriber::layer::SubscriberExt as _;

// ── capture ──────────────────────────────────────────────────────────────

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Captured {
    spans: Arc<Mutex<BTreeMap<u64, (String, Fields)>>>,
    events: Arc<Mutex<Vec<Fields>>>,
}

impl Captured {
    fn spans_named(&self, name: &str) -> Vec<Fields> {
        self.spans
            .lock()
            .unwrap()
            .values()
            .filter(|(span, _)| span == name)
            .map(|(_, fields)| fields.clone())
            .collect()
    }
    fn metric_events(&self) -> Vec<Fields> {
        self.events.lock().unwrap().clone()
    }
}

struct FieldVisitor<'a>(&'a mut Fields);
impl tracing::field::Visit for FieldVisitor<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields::new();
        attrs.record(&mut FieldVisitor(&mut fields));
        self.spans
            .lock()
            .unwrap()
            .insert(id.into_u64(), (attrs.metadata().name().into(), fields));
    }
    fn on_record(
        &self,
        id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if let Some((_, fields)) = self.spans.lock().unwrap().get_mut(&id.into_u64()) {
            values.record(&mut FieldVisitor(fields));
        }
    }
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() == METRIC_EVENT_TARGET {
            let mut fields = Fields::new();
            event.record(&mut FieldVisitor(&mut fields));
            self.events.lock().unwrap().push(fields);
        }
    }
}

fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::registry().with(captured.clone());
    let guard = tracing::subscriber::set_default(subscriber);
    (captured, guard)
}

// ── fixtures ─────────────────────────────────────────────────────────────

#[derive(Clone)]
struct AddOne(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<u32, u32> for AddOne {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Outcome::Next(input + 1)
    }
}

/// Hands out a fixed traceparent per run and records the links it was given.
#[derive(Default)]
struct FakeContext {
    runs: AtomicUsize,
    linked: Mutex<Vec<Vec<String>>>,
}

fn traceparent(run: usize) -> String {
    format!("00-{:032x}-{:016x}-01", 0xabc0 + run, 0x10 + run)
}

#[derive(Clone)]
struct SharedContext(Arc<FakeContext>);

impl TraceContextProvider for SharedContext {
    fn current_traceparent(&self) -> Option<String> {
        // Called while the run's Circuit span is current.
        assert_eq!(
            tracing::Span::current().metadata().map(|m| m.name()),
            Some("Circuit")
        );
        Some(traceparent(self.0.runs.fetch_add(1, Ordering::SeqCst)))
    }
    fn link_previous(&self, previous: &[String]) {
        self.0.linked.lock().unwrap().push(previous.to_vec());
    }
}

/// Fails selected appends once, like a lost store acknowledgement.
struct FailingStore {
    inner: InMemoryPersistenceStore,
    fail: Mutex<Option<PersistenceEventType>>,
}

#[async_trait::async_trait]
impl PersistenceStore for FailingStore {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let inject = {
            let mut fail = self.fail.lock().unwrap();
            let hit = *fail == Some(envelope.event_type);
            if hit {
                *fail = None;
            }
            hit
        };
        if inject {
            anyhow::bail!("injected append failure");
        }
        self.inner.append(envelope).await
    }
    async fn load(&self, trace_id: &str) -> anyhow::Result<Option<PersistedTrace>> {
        self.inner.load(trace_id).await
    }
    async fn resume(&self, trace_id: &str, step: u64) -> anyhow::Result<ResumeCursor> {
        self.inner.resume(trace_id, step).await
    }
    async fn complete(&self, trace_id: &str, completion: CompletionState) -> anyhow::Result<()> {
        self.inner.complete(trace_id, completion).await
    }
    async fn save_intervention(
        &self,
        trace_id: &str,
        intervention: Intervention,
    ) -> anyhow::Result<()> {
        self.inner.save_intervention(trace_id, intervention).await
    }
}

fn bus_with(store: Arc<dyn PersistenceStore>, trace_id: &str) -> Bus {
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new(trace_id));
    bus.insert(PersistenceHandle::from_arc(store));
    bus
}

// ── tests ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn circuit_span_carries_version_and_report() {
    let (captured, _guard) = capture();
    let calls = Arc::new(AtomicUsize::new(0));
    let axon = Axon::<u32, u32, String>::new("otel-report").then(AddOne(calls));
    let store = InMemoryPersistenceStore::new();
    let mut bus = bus_with(Arc::new(store), "otel-report-1");
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(report, ExecutionReport::Recorded { .. }));

    let mut plain = Bus::new();
    let report = axon.execute(1, &(), &mut plain).await;
    assert!(matches!(report, ExecutionReport::Unpersisted { .. }));

    let circuits = captured.spans_named("Circuit");
    assert_eq!(circuits.len(), 2);
    let reports: Vec<_> = circuits
        .iter()
        .map(|f| f["ranvier.persistence.report"].as_str())
        .collect();
    assert_eq!(reports, ["recorded", "unpersisted"]);
    for fields in &circuits {
        assert_eq!(fields["ranvier.circuit"], "otel-report");
        assert_eq!(
            fields["ranvier.schematic.version"],
            axon.schematic().schema_version
        );
        assert_eq!(fields["ranvier.resumed"], "false");
        assert!(!fields.contains_key("ranvier.resume.from_step"));
    }
    let nodes = captured.spans_named("Node");
    assert!(nodes.iter().any(|f| f.get("ranvier.step").is_some()
        && f.get("ranvier.compensation").map(String::as_str) == Some("false")));
    assert!(captured.metric_events().is_empty());
}

#[tokio::test]
async fn blocked_entry_reports_and_counts_before_any_effect() {
    let (captured, _guard) = capture();
    let calls = Arc::new(AtomicUsize::new(0));
    let axon = Axon::<u32, u32, String>::new("otel-blocked").then(AddOne(calls.clone()));
    let store = Arc::new(FailingStore {
        inner: InMemoryPersistenceStore::new(),
        fail: Mutex::new(Some(PersistenceEventType::Enter)),
    });
    let mut bus = bus_with(store, "otel-blocked-1");
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(
        report,
        ExecutionReport::BlockedBeforeEffect { .. }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // The span exists even though the run stopped at the entry record.
    let circuits = captured.spans_named("Circuit");
    assert_eq!(circuits.len(), 1);
    assert_eq!(
        circuits[0]["ranvier.persistence.report"],
        "blocked_before_effect"
    );
    let events = captured.metric_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["metric"], PERSISTENCE_WRITE_UNCONFIRMED);
    assert_eq!(events[0]["operation"], "intent");
    assert_eq!(events[0]["boundary"], "not_invoked");
    assert!(!events[0].contains_key("trace_id"));
}

#[tokio::test]
async fn unconfirmed_result_write_names_the_node() {
    let (captured, _guard) = capture();
    let calls = Arc::new(AtomicUsize::new(0));
    let axon = Axon::<u32, u32, String>::new("otel-result").then(AddOne(calls.clone()));
    let node_label = axon.schematic().nodes.last().unwrap().label.clone();
    let store = Arc::new(FailingStore {
        inner: InMemoryPersistenceStore::new(),
        fail: Mutex::new(Some(PersistenceEventType::Result)),
    });
    let mut bus = bus_with(store, "otel-result-1");
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(report, ExecutionReport::Unconfirmed { .. }));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let events = captured.metric_events();
    let effect: Vec<_> = events
        .iter()
        .filter(|e| e["metric"] == EFFECT_UNCONFIRMED)
        .collect();
    assert_eq!(effect.len(), 1);
    assert_eq!(effect[0]["circuit"], "otel-result");
    assert_eq!(effect[0]["node"], node_label);
    let writes: Vec<_> = events
        .iter()
        .filter(|e| e["metric"] == PERSISTENCE_WRITE_UNCONFIRMED)
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0]["operation"], "result");
    assert_eq!(writes[0]["boundary"], "may_have_run");
}

#[tokio::test]
async fn each_run_records_its_traceparent_and_a_resume_links_earlier_runs() {
    let (captured, _guard) = capture();
    let calls: Vec<_> = (0..3).map(|_| Arc::new(AtomicUsize::new(0))).collect();
    let axon = Axon::<u32, u32, String>::new("otel-resume")
        .then(AddOne(calls[0].clone()))
        .then(AddOne(calls[1].clone()))
        .then(AddOne(calls[2].clone()));
    let schematic = axon.schematic().clone();
    let store = InMemoryPersistenceStore::new();
    // A crashed first run: entry with input and traceparent, step 1 done.
    let first = traceparent(100);
    for (sequence, (event_type, step, kind, node, payload)) in [
        (
            PersistenceEventType::Enter,
            0,
            "Enter",
            None,
            Some(serde_json::json!({"input": 1, "traceparent": first})),
        ),
        (
            PersistenceEventType::Intent,
            1,
            "Intent",
            Some(1),
            Some(serde_json::json!(1)),
        ),
        (
            PersistenceEventType::Result,
            1,
            "Next",
            Some(1),
            Some(serde_json::json!({"Next": 2})),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        store
            .append(PersistenceEnvelope {
                trace_id: "otel-resume-1".into(),
                circuit: schematic.name.clone(),
                schematic_version: schematic.schema_version.clone(),
                event_sequence: sequence as u64,
                event_type,
                step,
                node_id: node.map(|index: usize| schematic.nodes[index].id.clone()),
                outcome_kind: kind.into(),
                timestamp_ms: 0,
                payload_hash: None,
                payload,
            })
            .await
            .unwrap();
    }

    let context = Arc::new(FakeContext::default());
    let mut bus = bus_with(Arc::new(store.clone()), "otel-resume-1");
    bus.insert(TraceContextHandle::new(SharedContext(context.clone())));
    let report = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(report, ExecutionReport::Recorded { .. }));
    let counts: Vec<_> = calls.iter().map(|c| c.load(Ordering::SeqCst)).collect();
    assert_eq!(counts, vec![0, 1, 1]);

    assert_eq!(*context.linked.lock().unwrap(), vec![vec![first.clone()]]);
    let trace = store.load("otel-resume-1").await.unwrap().unwrap();
    let enters: Vec<_> = trace
        .events
        .iter()
        .filter(|e| e.event_type == PersistenceEventType::Enter)
        .map(|e| e.payload.clone())
        .collect();
    assert_eq!(
        enters,
        vec![
            Some(serde_json::json!({"input": 1, "traceparent": first})),
            // A resumed run records only its own traceparent.
            Some(serde_json::json!({"traceparent": traceparent(0)})),
        ]
    );
    let circuit = &captured.spans_named("Circuit")[0];
    assert_eq!(circuit["ranvier.resumed"], "true");
    assert_eq!(circuit["ranvier.resume.from_step"], "2");
}

#[tokio::test]
async fn trace_with_traceparents_resumes_without_a_provider() {
    // What an older reader sees: the extra key is ignored and the input matches.
    let calls: Vec<_> = (0..2).map(|_| Arc::new(AtomicUsize::new(0))).collect();
    let axon = Axon::<u32, u32, String>::new("otel-compat")
        .then(AddOne(calls[0].clone()))
        .then(AddOne(calls[1].clone()));
    let schematic = axon.schematic().clone();
    let store = InMemoryPersistenceStore::new();
    store
        .append(PersistenceEnvelope {
            trace_id: "otel-compat-1".into(),
            circuit: schematic.name.clone(),
            schematic_version: schematic.schema_version.clone(),
            event_sequence: 0,
            event_type: PersistenceEventType::Enter,
            step: 0,
            node_id: None,
            outcome_kind: "Enter".into(),
            timestamp_ms: 0,
            payload_hash: None,
            payload: Some(serde_json::json!({"input": 4, "traceparent": traceparent(7)})),
        })
        .await
        .unwrap();
    let mut bus = bus_with(Arc::new(store.clone()), "otel-compat-1");
    // A different input is still refused: the input check reads only `input`.
    let refused = axon.execute(5, &(), &mut bus).await;
    assert!(matches!(
        refused,
        ExecutionReport::BlockedBeforeEffect { .. }
    ));
    let report = axon.execute(4, &(), &mut bus).await;
    match report {
        ExecutionReport::Recorded {
            result: Outcome::Next(value),
            ..
        } => assert_eq!(value, 6),
        other => panic!("unexpected report: {other:?}"),
    }
    // Without a provider no traceparent is written.
    let trace = store.load("otel-compat-1").await.unwrap().unwrap();
    assert!(
        trace.events[1..]
            .iter()
            .filter(|e| e.event_type == PersistenceEventType::Enter)
            .all(|e| e
                .payload
                .as_ref()
                .is_none_or(|p| p.get("traceparent").is_none()))
    );
}
