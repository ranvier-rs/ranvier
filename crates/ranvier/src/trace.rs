//! How the trace of a request goes on in the steps, which run later and elsewhere.

use std::sync::OnceLock;
use tracing::Span;

/// Finds the trace of whatever runs, and goes on with it. This library knows only the text
/// that is in the journal; `ranvier-observe` installs this.
#[derive(Clone, Copy, Debug)]
pub struct Traces {
    /// The `traceparent` (W3C) of the current span, if there is one.
    pub current: fn() -> Option<String>,
    /// Lets a new span belong to the trace of that `traceparent`.
    pub follow: fn(&Span, &str),
}

static INSTALLED: OnceLock<Traces> = OnceLock::new();

impl Traces {
    /// For the whole process. False if there is one already, which stays.
    pub fn install(self) -> bool {
        INSTALLED.set(self).is_ok()
    }

    pub(crate) fn current() -> Option<String> {
        (INSTALLED.get()?.current)()
    }

    pub(crate) fn follow(span: &Span, trace: Option<&str>) {
        if let (Some(traces), Some(trace)) = (INSTALLED.get(), trace) {
            (traces.follow)(span, trace);
        }
    }
}
