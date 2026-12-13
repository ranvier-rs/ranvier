//! Workflow signals that general tracing tools cannot derive from spans.
//!
//! - [`OtelTraceContext`] implements the runtime's
//!   [`TraceContextProvider`](ranvier_runtime::TraceContextProvider): each run
//!   records its W3C `traceparent` in the persisted trace, and a resumed run
//!   links the spans of the earlier runs of the same trace.
//! - [`WorkflowMetricsLayer`] turns the runtime's metric events
//!   (`target = "ranvier.metrics"`) into OpenTelemetry counters:
//!   `ranvier.effect.unconfirmed` (`circuit`, `node`) and
//!   `ranvier.persistence.write.unconfirmed` (`operation`, `boundary`).
//!
//! Trace ids are never metric attributes. A process that dies mid-run exports
//! no span for that run; open workflows left by a crash are visible through the
//! persisted trace (diagnosis), not through these signals.

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Meter};
use opentelemetry::trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState};
use ranvier_runtime::TraceContextProvider;
use ranvier_runtime::trace_context::{
    EFFECT_UNCONFIRMED, METRIC_EVENT_TARGET, PERSISTENCE_WRITE_UNCONFIRMED,
};
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// OpenTelemetry implementation of the runtime's trace context hook.
///
/// Requires a `tracing_opentelemetry` layer on the subscriber; without one
/// `current_traceparent` returns `None` and links are not recorded.
///
/// ```rust,ignore
/// bus.insert(ranvier_runtime::TraceContextHandle::new(OtelTraceContext));
/// ```
#[derive(Clone, Copy, Debug, Default)]
pub struct OtelTraceContext;

impl TraceContextProvider for OtelTraceContext {
    fn current_traceparent(&self) -> Option<String> {
        let context = tracing::Span::current().context();
        let span = context.span();
        format_traceparent(span.span_context())
    }

    fn link_previous(&self, previous: &[String]) {
        let current = tracing::Span::current();
        for traceparent in previous {
            if let Some(context) = parse_traceparent(traceparent) {
                current.add_link(context);
            }
        }
    }
}

/// `00-<trace id>-<span id>-<flags>` for a valid span context.
pub fn format_traceparent(context: &SpanContext) -> Option<String> {
    context.is_valid().then(|| {
        format!(
            "00-{}-{}-{:02x}",
            context.trace_id(),
            context.span_id(),
            context.trace_flags().to_u8()
        )
    })
}

/// Parses a version-00 W3C traceparent into a remote span context. Invalid
/// or all-zero identifiers are rejected.
pub fn parse_traceparent(value: &str) -> Option<SpanContext> {
    let mut parts = value.split('-');
    let (version, trace, span, flags) =
        (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some()
        || version != "00"
        || trace.len() != 32
        || span.len() != 16
        || flags.len() != 2
    {
        return None;
    }
    let trace_id = TraceId::from_hex(trace).ok()?;
    let span_id = SpanId::from_hex(span).ok()?;
    let flags = u8::from_str_radix(flags, 16).ok()?;
    let context = SpanContext::new(
        trace_id,
        span_id,
        TraceFlags::new(flags),
        true,
        TraceState::default(),
    );
    context.is_valid().then_some(context)
}

/// Counts the runtime's metric events. Add it to the same subscriber as the
/// application's other layers; it ignores every event outside
/// `target = "ranvier.metrics"`.
pub struct WorkflowMetricsLayer {
    effect_unconfirmed: Counter<u64>,
    write_unconfirmed: Counter<u64>,
}

impl WorkflowMetricsLayer {
    /// Creates the two counters on `meter` (for example one obtained from
    /// [`crate::metrics::ProtectedMeterProvider`]).
    pub fn new(meter: &Meter) -> Self {
        Self {
            effect_unconfirmed: meter
                .u64_counter(EFFECT_UNCONFIRMED)
                .with_description("Effects whose result write was not confirmed")
                .build(),
            write_unconfirmed: meter
                .u64_counter(PERSISTENCE_WRITE_UNCONFIRMED)
                .with_description(
                    "Executions that ended with an unconfirmed or blocking persistence write",
                )
                .build(),
        }
    }
}

#[derive(Default)]
struct MetricFields {
    metric: Option<String>,
    circuit: Option<String>,
    node: Option<String>,
    operation: Option<String>,
    boundary: Option<String>,
}

impl tracing::field::Visit for MetricFields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.set(field.name(), value.to_owned());
    }
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.set(field.name(), format!("{value:?}"));
    }
}

impl MetricFields {
    fn set(&mut self, name: &str, value: String) {
        let slot = match name {
            "metric" => &mut self.metric,
            "circuit" => &mut self.circuit,
            "node" => &mut self.node,
            "operation" => &mut self.operation,
            "boundary" => &mut self.boundary,
            _ => return,
        };
        *slot = Some(value);
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for WorkflowMetricsLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() != METRIC_EVENT_TARGET {
            return;
        }
        let mut fields = MetricFields::default();
        event.record(&mut fields);
        let value = |field: Option<String>| field.unwrap_or_else(|| "unknown".to_owned());
        match fields.metric.as_deref() {
            Some(EFFECT_UNCONFIRMED) => self.effect_unconfirmed.add(
                1,
                &[
                    KeyValue::new("circuit", value(fields.circuit)),
                    KeyValue::new("node", value(fields.node)),
                ],
            ),
            Some(PERSISTENCE_WRITE_UNCONFIRMED) => self.write_unconfirmed.add(
                1,
                &[
                    KeyValue::new("operation", value(fields.operation)),
                    KeyValue::new("boundary", value(fields.boundary)),
                ],
            ),
            _ => {}
        }
    }
}

/// Settings of [`OpenTraceMonitor`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct OpenTraceMonitorConfig {
    /// Time between two scans of the store. Default 60 seconds.
    pub interval: std::time::Duration,
    /// Most traces counted per scan; the rest are not counted and a warning
    /// is logged. Default 5,000.
    pub max_traces: usize,
}

impl Default for OpenTraceMonitorConfig {
    fn default() -> Self {
        Self {
            interval: std::time::Duration::from_secs(60),
            max_traces: 5_000,
        }
    }
}

impl OpenTraceMonitorConfig {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_interval(mut self, interval: std::time::Duration) -> Self {
        self.interval = interval;
        self
    }
    pub fn with_max_traces(mut self, max_traces: usize) -> Self {
        self.max_traces = max_traces;
        self
    }
}

type OpenCounts = std::collections::BTreeMap<(String, &'static str), u64>;

/// Reports `ranvier.workflow.open` (gauge; `circuit`, `reason` = `open`,
/// `pending_intent`, `terminal_without_completion`, `invalid`) by paging
/// through [`PersistenceStore::list_open`](ranvier_runtime::persistence::PersistenceStore::list_open)
/// on an interval. This is what spans cannot show: workflows a crashed
/// process left open. Alert on `reason="pending_intent"` staying above zero.
///
/// Each scan reads the store (see `list_open` for the per-store cost), so
/// choose the interval and `max_traces` for the store's size. Dropping the
/// monitor stops the scans.
pub struct OpenTraceMonitor {
    task: tokio::task::JoinHandle<()>,
    _gauge: opentelemetry::metrics::ObservableGauge<u64>,
}

impl OpenTraceMonitor {
    /// Starts scanning on the current Tokio runtime.
    pub fn spawn(
        store: std::sync::Arc<dyn ranvier_runtime::persistence::PersistenceStore>,
        meter: &Meter,
        config: OpenTraceMonitorConfig,
    ) -> Self {
        let counts = std::sync::Arc::new(std::sync::Mutex::new(OpenCounts::new()));
        let reported = counts.clone();
        let gauge = meter
            .u64_observable_gauge("ranvier.workflow.open")
            .with_description("Workflows whose stored trace is not completed")
            .with_callback(move |observer| {
                let counts = reported.lock().unwrap_or_else(|p| p.into_inner());
                for ((circuit, reason), value) in counts.iter() {
                    observer.observe(
                        *value,
                        &[
                            KeyValue::new("circuit", circuit.clone()),
                            KeyValue::new("reason", *reason),
                        ],
                    );
                }
            })
            .build();
        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(config.interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                match count_open_traces(store.as_ref(), config.max_traces).await {
                    Ok((fresh, truncated)) => {
                        if truncated {
                            tracing::warn!(
                                max_traces = config.max_traces,
                                "open-trace scan stopped at max_traces; ranvier.workflow.open is a lower bound"
                            );
                        }
                        let mut counts = counts.lock().unwrap_or_else(|p| p.into_inner());
                        // Series that went to zero report zero instead of their old value.
                        for value in counts.values_mut() {
                            *value = 0;
                        }
                        for (key, value) in fresh {
                            counts.insert(key, value);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(error = %error, "open-trace scan failed; keeping the previous counts");
                    }
                }
            }
        });
        Self {
            task,
            _gauge: gauge,
        }
    }
}

impl Drop for OpenTraceMonitor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Counts open traces by circuit and reason; `true` when `max_traces` cut the scan.
async fn count_open_traces(
    store: &dyn ranvier_runtime::persistence::PersistenceStore,
    max_traces: usize,
) -> anyhow::Result<(OpenCounts, bool)> {
    use ranvier_runtime::persistence::OpenTraceQuery;
    let mut counts = OpenCounts::new();
    let mut seen = 0usize;
    let mut cursor: Option<String> = None;
    loop {
        let mut query = OpenTraceQuery::new().with_limit(OpenTraceQuery::MAX_LIMIT);
        query.cursor = cursor.take();
        let page = store.list_open(query).await?;
        for trace in &page.traces {
            if seen == max_traces {
                return Ok((counts, true));
            }
            seen += 1;
            *counts
                .entry((trace.circuit.clone(), trace.reason.as_str()))
                .or_default() += 1;
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => return Ok((counts, false)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::metrics::MeterProvider as _;
    use opentelemetry_sdk::error::OTelSdkResult;
    use opentelemetry_sdk::metrics::{
        PeriodicReader, SdkMeterProvider, Temporality,
        data::{AggregatedMetrics, MetricData, ResourceMetrics},
        exporter::PushMetricExporter,
    };
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::SubscriberExt as _;

    type Points = std::collections::BTreeMap<String, Vec<(Vec<(String, String)>, u64)>>;
    struct Capture(Arc<Mutex<Points>>);
    impl PushMetricExporter for Capture {
        async fn export(&self, metrics: &ResourceMetrics) -> OTelSdkResult {
            let mut points = Points::new();
            for scope in metrics.scope_metrics() {
                for metric in scope.metrics() {
                    let mut values: Vec<_> = match metric.data() {
                        AggregatedMetrics::U64(MetricData::Sum(sum)) => sum
                            .data_points()
                            .map(|point| {
                                let mut attributes: Vec<_> = point
                                    .attributes()
                                    .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                                    .collect();
                                attributes.sort();
                                (attributes, point.value())
                            })
                            .collect(),
                        AggregatedMetrics::U64(MetricData::Gauge(gauge)) => gauge
                            .data_points()
                            .map(|point| {
                                let mut attributes: Vec<_> = point
                                    .attributes()
                                    .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                                    .collect();
                                attributes.sort();
                                (attributes, point.value())
                            })
                            .collect(),
                        _ => continue,
                    };
                    values.sort();
                    points.insert(metric.name().to_owned(), values);
                }
            }
            *self.0.lock().unwrap() = points;
            Ok(())
        }
        fn force_flush(&self) -> OTelSdkResult {
            Ok(())
        }
        fn shutdown_with_timeout(&self, _: std::time::Duration) -> OTelSdkResult {
            Ok(())
        }
        fn temporality(&self) -> Temporality {
            Temporality::Cumulative
        }
    }

    #[derive(Clone)]
    struct AddOne;
    #[async_trait::async_trait]
    impl ranvier_core::Transition<u32, u32> for AddOne {
        type Error = String;
        type Resources = ();
        async fn run(
            &self,
            input: u32,
            _: &(),
            _: &mut ranvier_core::Bus,
        ) -> ranvier_core::Outcome<u32, String> {
            ranvier_core::Outcome::Next(input + 1)
        }
    }

    /// Loses intent acknowledgements: each trace stays open with only its entry.
    struct EntryOnly(ranvier_runtime::persistence::InMemoryPersistenceStore);
    #[async_trait::async_trait]
    impl ranvier_runtime::persistence::PersistenceStore for EntryOnly {
        async fn append(
            &self,
            envelope: ranvier_runtime::persistence::PersistenceEnvelope,
        ) -> anyhow::Result<()> {
            if envelope.event_type == ranvier_runtime::PersistenceEventType::Intent {
                anyhow::bail!("lost acknowledgement");
            }
            self.0.append(envelope).await
        }
        async fn load(
            &self,
            id: &str,
        ) -> anyhow::Result<Option<ranvier_runtime::persistence::PersistedTrace>> {
            self.0.load(id).await
        }
        async fn resume(
            &self,
            id: &str,
            step: u64,
        ) -> anyhow::Result<ranvier_runtime::persistence::ResumeCursor> {
            self.0.resume(id, step).await
        }
        async fn complete(
            &self,
            id: &str,
            c: ranvier_runtime::persistence::CompletionState,
        ) -> anyhow::Result<()> {
            self.0.complete(id, c).await
        }
        async fn save_intervention(
            &self,
            id: &str,
            i: ranvier_runtime::persistence::Intervention,
        ) -> anyhow::Result<()> {
            self.0.save_intervention(id, i).await
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn monitor_reports_open_workflows_by_circuit_and_reason() {
        use ranvier_runtime::persistence::*;
        let backing = InMemoryPersistenceStore::new();
        let lossy = Arc::new(EntryOnly(backing.clone()));
        let completed = ranvier_runtime::Axon::<u32, u32, String>::new("orders").then(AddOne);
        for (id, store) in [
            ("o-1", lossy.clone() as Arc<dyn PersistenceStore>),
            ("o-2", lossy.clone()),
            ("o-3", Arc::new(backing.clone())),
        ] {
            let mut bus = ranvier_core::Bus::new();
            bus.insert(PersistenceTraceId::new(id));
            bus.insert(PersistenceHandle::from_arc(store));
            let _ = completed.execute(1, &(), &mut bus).await;
        }

        let (counts, truncated) = count_open_traces(&backing, 10).await.unwrap();
        assert!(!truncated);
        assert_eq!(counts.get(&("orders".to_owned(), "open")), Some(&2));
        let (_, truncated) = count_open_traces(&backing, 1).await.unwrap();
        assert!(truncated);

        let captured = Arc::new(Mutex::new(Points::new()));
        let provider = SdkMeterProvider::builder()
            .with_reader(
                PeriodicReader::builder(Capture(captured.clone()))
                    .with_interval(std::time::Duration::from_secs(3600))
                    .build(),
            )
            .build();
        let monitor = OpenTraceMonitor::spawn(
            Arc::new(backing.clone()),
            &provider.meter("ranvier"),
            OpenTraceMonitorConfig::new().with_interval(std::time::Duration::from_millis(20)),
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        provider.force_flush().unwrap();
        let points = captured.lock().unwrap().clone();
        assert_eq!(
            points["ranvier.workflow.open"],
            vec![(
                vec![
                    ("circuit".to_owned(), "orders".to_owned()),
                    ("reason".to_owned(), "open".to_owned())
                ],
                2
            )]
        );
        drop(monitor);
    }

    #[test]
    fn metric_events_become_counters_and_other_events_are_ignored() {
        let captured = Arc::new(Mutex::new(Points::new()));
        let provider = SdkMeterProvider::builder()
            .with_reader(
                PeriodicReader::builder(Capture(captured.clone()))
                    .with_interval(std::time::Duration::from_secs(3600))
                    .build(),
            )
            .build();
        let layer = WorkflowMetricsLayer::new(&provider.meter("ranvier"));
        let subscriber = tracing_subscriber::registry().with(layer);
        tracing::subscriber::with_default(subscriber, || {
            for _ in 0..2 {
                tracing::warn!(
                    target: METRIC_EVENT_TARGET,
                    metric = EFFECT_UNCONFIRMED,
                    circuit = %"orders",
                    node = %"Charge",
                    "effect result write unconfirmed"
                );
            }
            tracing::warn!(
                target: METRIC_EVENT_TARGET,
                metric = PERSISTENCE_WRITE_UNCONFIRMED,
                operation = %"intent",
                boundary = %"not_invoked",
                "persistence write unconfirmed"
            );
            // Same field names under another target are not counted.
            tracing::warn!(metric = EFFECT_UNCONFIRMED, circuit = %"x", node = %"y", "noise");
        });
        provider.force_flush().unwrap();
        let points = captured.lock().unwrap().clone();
        let pair = |k: &str, v: &str| (k.to_owned(), v.to_owned());
        assert_eq!(
            points[EFFECT_UNCONFIRMED],
            vec![(vec![pair("circuit", "orders"), pair("node", "Charge")], 2)]
        );
        assert_eq!(
            points[PERSISTENCE_WRITE_UNCONFIRMED],
            vec![(
                vec![pair("boundary", "not_invoked"), pair("operation", "intent")],
                1
            )]
        );
    }

    #[test]
    fn traceparent_round_trip() {
        let value = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let context = parse_traceparent(value).unwrap();
        assert!(context.is_remote());
        assert_eq!(format_traceparent(&context).as_deref(), Some(value));
    }

    #[test]
    fn invalid_traceparents_are_rejected() {
        for value in [
            "",
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-extra",
            "00-xyz-00f067aa0ba902b7-01",
        ] {
            assert!(parse_traceparent(value).is_none(), "{value}");
        }
    }
}
