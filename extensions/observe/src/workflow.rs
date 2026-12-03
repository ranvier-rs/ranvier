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
                    if let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() {
                        let mut values: Vec<_> = sum
                            .data_points()
                            .map(|point| {
                                let mut attributes: Vec<_> = point
                                    .attributes()
                                    .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                                    .collect();
                                attributes.sort();
                                (attributes, point.value())
                            })
                            .collect();
                        values.sort();
                        points.insert(metric.name().to_owned(), values);
                    }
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
