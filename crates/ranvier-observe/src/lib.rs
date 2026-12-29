//! Tells the outside how the executions of Ranvier go: traces and metrics over OTLP, and
//! metrics as Prometheus reads them.
//!
//! ```no_run
//! use ranvier::{Client, MemoryStore};
//! use ranvier_observe::Observe;
//! use tracing_subscriber::layer::SubscriberExt;
//!
//! # async fn serve() -> Result<(), Box<dyn std::error::Error>> {
//! let telemetry = Observe::new("payments")
//!     .send_to("http://collector:4318")
//!     .share_of_traces(0.1)
//!     .hide(["iban"])
//!     .start()?;
//! let subscriber = tracing_subscriber::registry().with(telemetry.layer());
//! tracing::subscriber::set_global_default(subscriber)?;
//!
//! let client = Client::new(MemoryStore::new());
//! telemetry.watch(&client);
//! // … serve, until the process has to end …
//! telemetry.shutdown().await?;
//! # Ok(())
//! # }
//! ```
//!
//! An execution is one trace, from the request that started it to its last step, whichever
//! processes that ran in. The metrics are:
//!
//! | Name | With | |
//! |---|---|---|
//! | `ranvier.step.duration` | `workflow`, `step`, `undo`, `outcome` | the attempts at the steps |
//! | `ranvier.execution.ended` | `workflow`, `state` | what runners have brought to an end |
//! | `ranvier.execution.held` | `workflow` | what waits for a person, see [`Telemetry::watch`] |
//! | `ranvier.execution.late` | `workflow` | what no runner has gone on with for a minute |
//! | `http.server.request.duration` | method, route, status | with the feature `http` |
//!
//! The application adds its own with `tracing`:
//! `tracing::info!(monotonic_counter.orders = 1, currency = "KRW")`, and so on with
//! `counter.`, `histogram.` and `gauge.`.

mod hide;
mod link;
mod outbound;
#[cfg(feature = "http")]
mod requests;
mod steps;
#[cfg(test)]
mod tests;
mod waiting;

#[cfg(feature = "http")]
pub use requests::Requests;

use hide::Hide;
use http::{HeaderName, HeaderValue, Uri};
use opentelemetry::metrics::{Meter, MeterProvider};
use opentelemetry::trace::TracerProvider;
use opentelemetry::{InstrumentationScope, KeyValue};
use opentelemetry_otlp::{
    Compression, MetricExporter, SpanExporter, WithExportConfig, WithHttpConfig,
};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{Sampler, SdkTracerProvider};
use outbound::Outbound;
use prometheus::{Registry, TextEncoder};
use ranvier::{Client, Store};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use steps::Steps;
use tokio::task::AbortHandle;
use tracing::{Metadata, Subscriber};
use tracing_opentelemetry::MetricsLayer;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::registry::LookupSpan;
use waiting::Waiting;

/// How long one call to the collector may take, and the end.
const TIMEOUT: Duration = Duration::from_secs(5);

/// What is told, and to whom.
#[derive(Clone)]
#[must_use]
pub struct Observe {
    service: String,
    collector: Option<String>,
    headers: HashMap<String, String>,
    attributes: Vec<(String, String)>,
    hide: Vec<String>,
    share: f64,
    every: Duration,
}

impl fmt::Debug for Observe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A header may be a password.
        f.debug_struct("Observe")
            .field("service", &self.service)
            .field("collector", &self.collector)
            .finish_non_exhaustive()
    }
}

/// Why nothing can be told, or was not to the end.
#[derive(Debug)]
#[non_exhaustive]
pub enum ObserveError {
    /// The service has no name.
    Service,
    /// The address is not `http://` or `https://`, a host and maybe a path, or it has a
    /// password in it, which belongs into a [header](Observe::header).
    Address,
    /// It is no header. This is its name.
    Header(String),
    /// The share of the traces is not from 0 to 1.
    Share,
    /// The time between two reports is 0.
    Every,
    /// It could not be set up, and why.
    Setup(String),
    /// Something was not sent before the end, and what.
    Lost(String),
}

impl fmt::Display for ObserveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Service => f.write_str("the service needs a name"),
            Self::Address => f.write_str(
                "the address of the collector must be http:// or https://, a host and maybe a path",
            ),
            Self::Header(name) => write!(f, "{name:?} cannot be a header, or its value cannot"),
            Self::Share => f.write_str("the share of the traces must be from 0 to 1"),
            Self::Every => f.write_str("the time between two reports must be more than 0"),
            Self::Setup(why) => write!(f, "telemetry cannot be set up: {why}"),
            Self::Lost(why) => write!(f, "the last of the telemetry was not sent: {why}"),
        }
    }
}

impl std::error::Error for ObserveError {}

impl Observe {
    /// With the name that the service has for whoever looks at it. Nothing leaves the
    /// process yet: there is [`Telemetry::prometheus`] for whoever comes to ask.
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            collector: None,
            headers: HashMap::new(),
            attributes: Vec::new(),
            hide: Vec::new(),
            share: 1.0,
            every: Duration::from_secs(60),
        }
    }

    /// Sends traces and metrics to a collector that takes OTLP over HTTP. This is its
    /// address without `/v1/traces`, such as `http://collector:4318`.
    pub fn send_to(self, collector: impl Into<String>) -> Self {
        Self {
            collector: Some(collector.into()),
            ..self
        }
    }

    /// A header for the collector, such as one with a password.
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// Something that is true of all this process tells, such as
    /// `deployment.environment.name`. `OTEL_RESOURCE_ATTRIBUTES` is read as well.
    pub fn attribute(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.attributes.push((name.into(), value.into()));
        self
    }

    /// Keeps only this share of the traces, from 0 to 1. A trace is there as a whole or not
    /// at all. The metrics count everything.
    pub fn share_of_traces(self, share: f64) -> Self {
        Self { share, ..self }
    }

    /// Also hides the values whose names have one of these in them. Those of passwords,
    /// tokens, sessions, email addresses and the like always are.
    ///
    /// It looks at names only. Do not write into the text of a message what nobody may know.
    pub fn hide(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.hide.extend(names.into_iter().map(Into::into));
        self
    }

    /// How often the metrics are sent. Without this it is every minute.
    pub fn every(self, every: Duration) -> Self {
        Self { every, ..self }
    }

    fn check(&self) -> Result<Option<String>, ObserveError> {
        if self.service.trim().is_empty() {
            return Err(ObserveError::Service);
        }
        if !(0.0..=1.0).contains(&self.share) {
            return Err(ObserveError::Share);
        }
        if self.every.is_zero() {
            return Err(ObserveError::Every);
        }
        for (name, value) in &self.headers {
            let is_name = HeaderName::try_from(name).is_ok();
            if !is_name || HeaderValue::try_from(value).is_err() {
                return Err(ObserveError::Header(name.clone()));
            }
        }
        self.collector.as_deref().map(address).transpose()
    }

    /// Begins to tell. Nothing is until the [layer](Telemetry::layer) is there.
    ///
    /// # Errors
    ///
    /// If the settings make no sense. It does not find out whether the collector answers:
    /// the service runs without it, and the log says when nothing can be sent.
    pub fn start(self) -> Result<Telemetry, ObserveError> {
        let collector = self.check()?;
        let hide = Hide::new(&self.hide);
        let setup = |error: &dyn fmt::Display| ObserveError::Setup(error.to_string());

        let own = self.attributes.into_iter();
        let resource = Resource::builder()
            .with_attributes(own.map(|(name, value)| KeyValue::new(name, value)))
            .with_service_name(self.service)
            // Two processes must not count into the same number.
            .with_attribute(KeyValue::new(
                "service.instance.id",
                uuid::Uuid::new_v4().to_string(),
            ))
            .build();
        let share = Sampler::TraceIdRatioBased(self.share);
        let mut traces = SdkTracerProvider::builder()
            .with_resource(resource.clone())
            .with_sampler(Sampler::ParentBased(Box::new(share)));
        let registry = Registry::new();
        let prometheus = opentelemetry_prometheus::exporter()
            .with_registry(registry.clone())
            .build()
            .map_err(|error| setup(&error))?;
        let mut metrics = SdkMeterProvider::builder()
            .with_resource(resource)
            .with_reader(prometheus);
        if let Some(collector) = collector {
            let way = SpanExporter::builder()
                .with_http()
                .with_endpoint(format!("{collector}/v1/traces"))
                .with_timeout(TIMEOUT)
                .with_headers(self.headers.clone())
                .with_compression(Compression::Gzip)
                .build()
                .map_err(|error| setup(&error))?;
            let hide = hide.clone();
            traces = traces.with_batch_exporter(Outbound { way, hide });
            let way = MetricExporter::builder()
                .with_http()
                .with_endpoint(format!("{collector}/v1/metrics"))
                .with_timeout(TIMEOUT)
                .with_headers(self.headers)
                .with_compression(Compression::Gzip)
                .build()
                .map_err(|error| setup(&error))?;
            let reader = PeriodicReader::builder(way).with_interval(self.every);
            metrics = metrics.with_reader(reader.build());
        }
        let metrics = metrics.build();
        let meter = metrics.meter_with_scope(scope());
        link::install();
        Ok(Telemetry(Arc::new(Shared {
            traces: traces.build(),
            metrics,
            registry,
            waiting: Waiting::new(&meter),
            meter,
            hide,
            watches: Mutex::default(),
        })))
    }
}

fn scope() -> InstrumentationScope {
    let scope = InstrumentationScope::builder("ranvier");
    scope.with_version(env!("CARGO_PKG_VERSION")).build()
}

/// Without the slash at its end.
fn address(text: &str) -> Result<String, ObserveError> {
    let address: Uri = text.parse().map_err(|_| ObserveError::Address)?;
    let is_http = matches!(address.scheme_str(), Some("http" | "https"));
    let host = address.authority().map(http::uri::Authority::as_str);
    let is_plain = host.is_some_and(|host| !host.contains('@')) && !text.contains(['?', '#']);
    if is_http && is_plain {
        Ok(text.trim_end_matches('/').to_owned())
    } else {
        Err(ObserveError::Address)
    }
}

/// What tells the outside. It is cheap to clone, and all clones are the same one.
#[derive(Clone)]
#[must_use = "the end has to wait for what is not sent yet"]
pub struct Telemetry(Arc<Shared>);

struct Shared {
    traces: SdkTracerProvider,
    metrics: SdkMeterProvider,
    meter: Meter,
    registry: Registry,
    waiting: Waiting,
    hide: Hide,
    watches: Mutex<Vec<AbortHandle>>,
}

impl fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Telemetry")
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.stop_watching();
    }
}

impl Shared {
    fn stop_watching(&self) {
        let mut watches = self.watches.lock().unwrap_or_else(PoisonError::into_inner);
        watches.drain(..).for_each(|watch| watch.abort());
    }
}

/// What the library that sends says of itself is for the log, and would never end here.
fn is_about_sending(metadata: &Metadata<'_>) -> bool {
    metadata.target().starts_with("opentelemetry")
}

impl Telemetry {
    /// For the subscriber of the application, next to its log. It sees whatever that one
    /// lets through: the numbers of the steps need the level `INFO` of `ranvier`.
    pub fn layer<S>(&self) -> impl Layer<S> + Send + Sync + use<S>
    where
        S: Subscriber + for<'a> LookupSpan<'a> + Send + Sync,
    {
        let hide = self.0.hide.clone();
        // The name of a number is `counter.…`, and that of a label what is hidden.
        let is_safe = move |metadata: &Metadata<'_>| {
            let mut names = metadata.fields().iter().map(|field| field.name());
            !is_about_sending(metadata) && !names.any(|name| hide.covers(name))
        };
        let numbers = MetricsLayer::new(self.0.metrics.clone()).with_filter(filter_fn(is_safe));
        let steps = Steps::new(&self.0.meter).with_filter(filter_fn(Steps::wants));
        tracing_opentelemetry::layer()
            .with_tracer(self.0.traces.tracer_with_scope(scope()))
            .with_location(false)
            .with_threads(false)
            .with_tracked_inactivity(false)
            .with_filter(filter_fn(|metadata| !is_about_sending(metadata)))
            .and_then(numbers)
            .and_then(steps)
    }

    /// Counts every minute what waits for a person, and what no runner has gone on with.
    /// Each process that does this has the same numbers: look at the largest, not at the sum.
    ///
    /// # Panics
    ///
    /// Outside of a Tokio runtime.
    pub fn watch<S: Store>(&self, client: &Client<S>) {
        let (waiting, client) = (self.0.waiting.clone(), client.clone());
        let watch = tokio::spawn(async move {
            loop {
                if let Err(error) = waiting.count(&client).await {
                    tracing::warn!(%error, "the executions that wait cannot be counted");
                }
                tokio::time::sleep(waiting::EVERY).await;
            }
        });
        let watches = self.0.watches.lock();
        let mut watches = watches.unwrap_or_else(PoisonError::into_inner);
        watches.push(watch.abort_handle());
    }

    /// For the routes of a server: `Routes::policy(telemetry.requests())`, around all others.
    #[cfg(feature = "http")]
    pub fn requests(&self) -> Requests {
        Requests::new(&self.0.meter)
    }

    /// All metrics as they are now, in the text format of Prometheus (version 0.0.4). Do not
    /// show them to everybody: they say what the service does, and how much of it.
    pub fn prometheus(&self) -> String {
        let all = self.0.registry.gather();
        TextEncoder::new()
            .encode_to_string(&all)
            .unwrap_or_else(|error| {
                tracing::error!(%error, "the metrics cannot be written");
                String::new()
            })
    }

    /// Sends what is left. Call it after everything else has ended; nothing is told after it.
    ///
    /// # Errors
    ///
    /// If that did not work, or takes more than 10 seconds.
    pub async fn shutdown(&self) -> Result<(), ObserveError> {
        self.0.stop_watching();
        let (traces, metrics) = (self.0.traces.clone(), self.0.metrics.clone());
        let end = tokio::task::spawn_blocking(move || {
            // All of it, whatever happens to the first. The end alone does not say that the
            // last traces were lost.
            let last = traces.force_flush();
            let traces = traces.shutdown_with_timeout(TIMEOUT);
            metrics.shutdown_with_timeout(TIMEOUT).and(last).and(traces)
        });
        let end = tokio::time::timeout(TIMEOUT * 2, end).await;
        let lost = |why: &dyn fmt::Display| ObserveError::Lost(why.to_string());
        let end = end.map_err(|_| lost(&"the collector does not answer"))?;
        let end = end.map_err(|error| lost(&error))?;
        end.map_err(|error| lost(&error))
    }
}
