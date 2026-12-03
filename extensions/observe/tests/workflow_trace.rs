//! End to end with a real `tracing-opentelemetry` layer: each run records the
//! traceparent of its exported `Circuit` span, and a later run of the same
//! trace links the earlier run's span.
#![cfg(feature = "otlp")]

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_observe::workflow::{OtelTraceContext, format_traceparent};
use ranvier_runtime::persistence::*;
use ranvier_runtime::{Axon, ExecutionReport, TraceContextHandle};
use std::sync::{Arc, Mutex};
use tracing_subscriber::layer::SubscriberExt as _;

#[derive(Clone, Debug, Default)]
struct Spans(Arc<Mutex<Vec<SpanData>>>);
impl SpanExporter for Spans {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        self.0.lock().unwrap().extend(batch);
        Ok(())
    }
}

#[derive(Clone)]
struct AddOne;
#[async_trait::async_trait]
impl Transition<u32, u32> for AddOne {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(input + 1)
    }
}

/// Loses the first intent acknowledgement, so the first run stops before its effect.
struct LoseFirstIntent {
    inner: InMemoryPersistenceStore,
    armed: Mutex<bool>,
}
#[async_trait::async_trait]
impl PersistenceStore for LoseFirstIntent {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let lose = {
            let mut armed = self.armed.lock().unwrap();
            let lose = *armed && envelope.event_type == PersistenceEventType::Intent;
            if lose {
                *armed = false;
            }
            lose
        };
        if lose {
            anyhow::bail!("lost acknowledgement");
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

#[tokio::test]
async fn second_run_links_the_first_runs_circuit_span() {
    let spans = Spans::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("ranvier-test")));
    let _guard = tracing::subscriber::set_default(subscriber);

    let backing = InMemoryPersistenceStore::new();
    let store = Arc::new(LoseFirstIntent {
        inner: backing.clone(),
        armed: Mutex::new(true),
    });
    let axon = Axon::<u32, u32, String>::new("linked").then(AddOne);
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new("linked-1"));
    bus.insert(PersistenceHandle::from_arc(store));
    bus.insert(TraceContextHandle::new(OtelTraceContext));

    let first = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(first, ExecutionReport::BlockedBeforeEffect { .. }));
    let second = axon.execute(1, &(), &mut bus).await;
    assert!(matches!(second, ExecutionReport::Recorded { .. }));
    provider.force_flush().unwrap();

    let exported = spans.0.lock().unwrap().clone();
    let circuits: Vec<_> = exported.iter().filter(|s| s.name == "Circuit").collect();
    assert_eq!(circuits.len(), 2);
    let traceparents: Vec<_> = circuits
        .iter()
        .map(|s| format_traceparent(&s.span_context).unwrap())
        .collect();

    // Each run's Enter event holds that run's exported span.
    let trace = backing.load("linked-1").await.unwrap().unwrap();
    let recorded: Vec<_> = trace
        .events
        .iter()
        .filter(|e| e.event_type == PersistenceEventType::Enter)
        .map(|e| {
            e.payload.as_ref().unwrap()["traceparent"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(recorded, traceparents);

    // The second run links the first.
    assert!(circuits[0].links.is_empty());
    let links: Vec<_> = circuits[1]
        .links
        .iter()
        .map(|link| format_traceparent(&link.span_context).unwrap())
        .collect();
    assert_eq!(links, vec![traceparents[0].clone()]);

    let report_attribute = |span: &SpanData| {
        span.attributes
            .iter()
            .find(|kv| kv.key.as_str() == "ranvier.persistence.report")
            .map(|kv| kv.value.to_string())
    };
    assert_eq!(
        report_attribute(circuits[0]).as_deref(),
        Some("blocked_before_effect")
    );
    assert_eq!(report_attribute(circuits[1]).as_deref(), Some("recorded"));
}
