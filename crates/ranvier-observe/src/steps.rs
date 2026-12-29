//! The numbers of the steps, from the spans that `ranvier` makes of them.

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram, Meter};
use std::fmt;
use std::time::Instant;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Metadata, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

const STEP: &str = "ranvier::step";
const END: &str = "ranvier::execution";

/// In seconds. A step may be a query or a call that takes minutes.
const TIMES: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0,
];

#[derive(Debug)]
pub(crate) struct Steps {
    attempts: Histogram<f64>,
    ends: Counter<u64>,
}

/// An attempt that is under way.
struct Attempt {
    begun: Instant,
    said: Said,
}

/// What a span says of itself.
#[derive(Default)]
struct Said {
    workflow: String,
    step: String,
    undo: bool,
    outcome: Option<String>,
    state: Option<String>,
}

impl Visit for Said {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "workflow" => value.clone_into(&mut self.workflow),
            // The way to it is of no use for a sum.
            "step" => {
                let name = value.rsplit('/').next().unwrap_or_default();
                name.clone_into(&mut self.step);
            }
            "outcome" => self.outcome = Some(value.to_owned()),
            "state" => self.state = Some(value.to_owned()),
            _ => {}
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        if field.name() == "undo" {
            self.undo = value;
        }
    }

    fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}
}

impl Steps {
    pub(crate) fn new(meter: &Meter) -> Self {
        let attempts = meter.f64_histogram("ranvier.step.duration");
        let ends = meter.u64_counter("ranvier.execution.ended");
        Self {
            attempts: attempts
                .with_unit("s")
                .with_description("How long the attempts at the steps took")
                .with_boundaries(TIMES.to_vec())
                .build(),
            ends: ends
                .with_description("Executions that runners have brought to an end")
                .build(),
        }
    }

    pub(crate) fn wants(metadata: &Metadata<'_>) -> bool {
        metadata.is_span() && [STEP, END].contains(&metadata.target())
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Steps {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        let mut said = Said::default();
        attributes.record(&mut said);
        if attributes.metadata().target() == STEP {
            if let Some(span) = context.span(id) {
                let begun = Instant::now();
                span.extensions_mut().insert(Attempt { begun, said });
            }
        } else if let Some(state) = said.state {
            let of = [
                KeyValue::new("workflow", said.workflow),
                KeyValue::new("state", state),
            ];
            self.ends.add(1, &of);
        }
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, context: Context<'_, S>) {
        if let Some(span) = context.span(id)
            && let Some(attempt) = span.extensions_mut().get_mut::<Attempt>()
        {
            values.record(&mut attempt.said);
        }
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let attempt = context
            .span(&id)
            .and_then(|span| span.extensions_mut().remove::<Attempt>());
        if let Some(Attempt { begun, said }) = attempt {
            // One that says nothing was given up: it has panicked, or taken too long.
            let outcome = said.outcome.unwrap_or_else(|| "unknown".to_owned());
            let of = [
                KeyValue::new("workflow", said.workflow),
                KeyValue::new("step", said.step),
                KeyValue::new("undo", said.undo),
                KeyValue::new("outcome", outcome),
            ];
            self.attempts.record(begun.elapsed().as_secs_f64(), &of);
        }
    }
}
