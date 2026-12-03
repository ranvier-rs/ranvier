//! Connects Ranvier executions to a distributed tracing system without making
//! the runtime depend on OpenTelemetry.
//!
//! The runtime records each run's W3C `traceparent` in that run's `Enter`
//! event when a [`TraceContextHandle`] is on the Bus, and hands the
//! traceparents of earlier runs of the same persisted trace to
//! [`TraceContextProvider::link_previous`] when it resumes. `ranvier-observe`
//! (feature `otlp`) provides the OpenTelemetry implementation; any other
//! tracing backend can implement the trait.
//!
//! Both methods are called while the run's `Circuit` span is the current span.

use std::sync::Arc;

/// Reads and links trace context for the current `Circuit` span.
pub trait TraceContextProvider: Send + Sync {
    /// W3C `traceparent` of the current span, if a tracing layer that knows
    /// trace context is active.
    fn current_traceparent(&self) -> Option<String>;
    /// Called once per resumed run with the traceparents recorded by earlier
    /// runs of the same trace, oldest first.
    fn link_previous(&self, previous: &[String]);
}

/// Bus resource that carries a [`TraceContextProvider`].
///
/// ```rust,ignore
/// bus.insert(TraceContextHandle::new(my_provider));
/// ```
#[derive(Clone)]
pub struct TraceContextHandle(Arc<dyn TraceContextProvider>);

impl TraceContextHandle {
    /// Wrap a provider for insertion into the Bus.
    pub fn new(provider: impl TraceContextProvider + 'static) -> Self {
        Self(Arc::new(provider))
    }

    /// Wrap a shared provider.
    pub fn from_arc(provider: Arc<dyn TraceContextProvider>) -> Self {
        Self(provider)
    }

    /// The wrapped provider.
    pub fn provider(&self) -> &dyn TraceContextProvider {
        self.0.as_ref()
    }
}

impl std::fmt::Debug for TraceContextHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TraceContextHandle")
    }
}

/// Target of the `tracing` events that `ranvier-observe` turns into metrics.
///
/// Each event carries a `metric` field naming the instrument:
/// - `ranvier.effect.unconfirmed` with `circuit` and `node`: an effect ran (or
///   may have run) and its result write was not confirmed;
/// - `ranvier.persistence.write.unconfirmed` with `operation` and `boundary`:
///   an execution ended with an unconfirmed or blocking persistence write.
pub const METRIC_EVENT_TARGET: &str = "ranvier.metrics";

/// Name of the effect-result counter event.
pub const EFFECT_UNCONFIRMED: &str = "ranvier.effect.unconfirmed";
/// Name of the persistence-write counter event.
pub const PERSISTENCE_WRITE_UNCONFIRMED: &str = "ranvier.persistence.write.unconfirmed";
