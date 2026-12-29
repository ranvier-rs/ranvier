//! The trace of an execution, whose steps run later and in other processes.
//!
//! What is written of it is the `traceparent` of the W3C.

use opentelemetry::Context;
use opentelemetry::trace::{SpanContext, SpanId, TraceContextExt, TraceFlags, TraceId, TraceState};
use ranvier::Traces;
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt;

/// From now on an execution knows the trace it was started in.
pub(crate) fn install() {
    // It is the same for every one that was started before.
    Traces { current, follow }.install();
}

fn current() -> Option<String> {
    // Whatever starts by itself has a trace of its own, so that its steps are in one.
    write(&Span::current()).or_else(|| {
        let start = tracing::info_span!(target: "ranvier::execution", "start");
        write(&start)
    })
}

fn write(span: &Span) -> Option<String> {
    let context = span.context();
    let own = context.span().span_context().clone();
    own.is_valid().then(|| {
        let (trace, span) = (own.trace_id(), own.span_id());
        format!("00-{trace}-{span}-{:02x}", own.trace_flags().to_u8())
    })
}

/// Lets a span belong to that trace. A text that says none lets it be.
pub(crate) fn follow(span: &Span, trace: &str) {
    if let Some(parent) = read(trace) {
        // It is refused if nobody looks at this span.
        _ = span.set_parent(Context::new().with_remote_span_context(parent));
    }
}

fn read(text: &str) -> Option<SpanContext> {
    let mut parts = text.split('-');
    let mut next = |length: usize| {
        let part = parts.next()?;
        let is_hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
        (part.len() == length && part.bytes().all(is_hex)).then_some(part)
    };
    let (version, trace, span, flags) = (next(2)?, next(32)?, next(16)?, next(2)?);
    if version != "00" || parts.next().is_some() {
        return None;
    }
    let flags = TraceFlags::new(u8::from_str_radix(flags, 16).ok()?);
    let context = SpanContext::new(
        TraceId::from_hex(trace).ok()?,
        SpanId::from_hex(span).ok()?,
        flags & TraceFlags::SAMPLED,
        true,
        TraceState::default(),
    );
    context.is_valid().then_some(context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_003_a_traceparent_is_read_strictly() {
        let good = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let context = read(good).unwrap();
        assert!(context.is_remote() && context.is_sampled());
        assert_eq!(context.span_id().to_string(), "00f067aa0ba902b7");
        let not_sampled = read(&good.replace("-01", "-02")).unwrap();
        assert_eq!(not_sampled.trace_flags().to_u8(), 0);
        for bad in [
            "",
            "00",
            "01-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-",
            "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
            "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
            "00-4bf92f3577b34da6a3ce929d0e0e473-00f067aa0ba902b7-01",
            "00-+bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        ] {
            assert!(read(bad).is_none(), "{bad}");
        }
    }
}
