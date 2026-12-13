//! Real-collector fixture for the 0.53 workflow signals: a run blocked before
//! its effect and a later run of the same trace (span link), and a run whose
//! result write is lost (`ranvier.effect.unconfirmed`). Prints the recorded
//! traceparents as JSON for the collector assertions.
use async_trait::async_trait;
use opentelemetry::metrics::MeterProvider;
use ranvier_core::prelude::*;
use ranvier_observe::{
    otlp::{Protocol, Providers, SampleRatio},
    redaction::{Mode, Policy},
    workflow::{OtelTraceContext, WorkflowMetricsLayer},
};
use ranvier_runtime::persistence::*;
use ranvier_runtime::{Axon, ExecutionReport, TraceContextHandle};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tracing::instrument::WithSubscriber;
use tracing_subscriber::prelude::*;

#[derive(Clone)]
struct ReserveStock;
#[async_trait]
impl Transition<u32, u32> for ReserveStock {
    type Error = String;
    type Resources = ();
    async fn run(&self, value: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
        Outcome::Next(value + 1)
    }
}

/// Loses the first append of one event type, like a lost acknowledgement.
struct LoseOnce {
    inner: InMemoryPersistenceStore,
    lose: Mutex<Option<PersistenceEventType>>,
}
#[async_trait]
impl PersistenceStore for LoseOnce {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        let lose = {
            let mut armed = self.lose.lock().unwrap();
            let hit = *armed == Some(envelope.event_type);
            if hit {
                *armed = None;
            }
            hit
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

fn bus(store: Arc<dyn PersistenceStore>, trace_id: &str) -> Bus {
    let mut bus = Bus::new();
    bus.insert(PersistenceTraceId::new(trace_id));
    bus.insert(PersistenceHandle::from_arc(store));
    bus.insert(TraceContextHandle::new(OtelTraceContext));
    bus
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let endpoint = std::env::var("RANVIER_OTLP_ENDPOINT")?;
    let providers = Providers::build(
        "ranvier-workflow-smoke",
        &endpoint,
        Protocol::Grpc,
        Policy::new(Mode::Public, "")?,
        SampleRatio::new(1.0)?,
        Duration::from_secs(3),
    )?;
    let meter = providers.metrics.meter("ranvier");
    let subscriber = tracing_subscriber::registry()
        .with(providers.tracing_layer())
        .with(WorkflowMetricsLayer::new(&meter));
    let dispatch = tracing::Dispatch::new(subscriber);
    let axon = Axon::<u32, u32, String>::new("fulfillment").then(ReserveStock);

    let (linked, unconfirmed) = async {
        let backing = InMemoryPersistenceStore::new();
        let store = Arc::new(LoseOnce {
            inner: backing.clone(),
            lose: Mutex::new(Some(PersistenceEventType::Intent)),
        });
        let first = axon
            .execute(1, &(), &mut bus(store.clone(), "wf-linked"))
            .await;
        let second = axon.execute(1, &(), &mut bus(store, "wf-linked")).await;
        let trace = backing.load("wf-linked").await.unwrap().unwrap();
        let traceparents: Vec<String> = trace
            .events
            .iter()
            .filter(|e| e.event_type == PersistenceEventType::Enter)
            .filter_map(|e| {
                e.payload
                    .as_ref()?
                    .get("traceparent")?
                    .as_str()
                    .map(str::to_owned)
            })
            .collect();
        let linked = matches!(first, ExecutionReport::BlockedBeforeEffect { .. })
            && matches!(second, ExecutionReport::Recorded { .. })
            && traceparents.len() == 2;

        let lossy = Arc::new(LoseOnce {
            inner: InMemoryPersistenceStore::new(),
            lose: Mutex::new(Some(PersistenceEventType::Result)),
        });
        let third = axon
            .execute(1, &(), &mut bus(lossy, "wf-unconfirmed"))
            .await;
        let unconfirmed = matches!(third, ExecutionReport::Unconfirmed { .. });
        ((linked, traceparents), unconfirmed)
    }
    .with_subscriber(dispatch)
    .await;
    providers
        .shutdown()
        .map_err(|signals| format!("telemetry shutdown failed: {signals:?}"))?;
    println!(
        "{}",
        serde_json::json!({
            "linked_scenario": linked.0,
            "traceparents": linked.1,
            "unconfirmed_scenario": unconfirmed,
        })
    );
    if !(linked.0 && unconfirmed) {
        return Err("scenario reports differ from the fixture".into());
    }
    Ok(())
}
