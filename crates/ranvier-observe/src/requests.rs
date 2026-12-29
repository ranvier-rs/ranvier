//! Requests over HTTP.

use crate::link;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Histogram, Meter};
use ranvier_http::http::{HeaderMap, Method, StatusCode};
use ranvier_http::{Contract, Next, Policy, Request, Response};
use std::sync::Arc;
use std::time::Instant;
use tracing::Instrument;

const TIMES: [f64; 14] = [
    0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
];

/// Makes a span of every request, and measures it. See
/// [`Telemetry::requests`](crate::Telemetry::requests).
#[derive(Clone, Debug)]
#[must_use]
pub struct Requests {
    durations: Histogram<f64>,
    continues: bool,
}

impl Requests {
    pub(crate) fn new(meter: &Meter) -> Self {
        let durations = meter
            .f64_histogram("http.server.request.duration")
            .with_unit("s")
            .with_description("How long it took until an answer began")
            .with_boundaries(TIMES.to_vec())
            .build();
        Self {
            durations,
            continues: false,
        }
    }

    /// Goes on with the trace that a request comes with, in its header `traceparent`.
    ///
    /// Only for a server that is asked by other services of yours: anybody who can send this
    /// header decides which traces are kept, and what they are mixed with.
    pub fn from_other_services(self) -> Self {
        Self {
            continues: true,
            ..self
        }
    }
}

/// It is measured also if nobody waits for the answer any more.
struct Measured {
    durations: Histogram<f64>,
    begun: Instant,
    method: &'static str,
    route: Option<String>,
    status: Option<StatusCode>,
}

impl Drop for Measured {
    fn drop(&mut self) {
        let mut of = vec![KeyValue::new("http.request.method", self.method)];
        if let Some(route) = self.route.take() {
            of.push(KeyValue::new("http.route", route));
        }
        of.push(match self.status {
            Some(status) => {
                let status = i64::from(status.as_u16());
                KeyValue::new("http.response.status_code", status)
            }
            None => KeyValue::new("error.type", "gone"),
        });
        let duration = self.begun.elapsed().as_secs_f64();
        self.durations.record(duration, &of);
    }
}

impl<S: Send + Sync + 'static> Policy<S> for Requests {
    fn describe(&self, _: &mut Contract) {}

    async fn around(&self, request: Request, _: &Arc<S>, next: Next) -> Response {
        let method = known(request.method());
        let route = next.contract().map(|contract| contract.path.clone());
        let span = tracing::info_span!(
            target: "ranvier::http", "request",
            otel.name = format!("{method} {}", route.as_deref().unwrap_or_default()).trim_end(),
            otel.kind = "server",
            otel.status_code = tracing::field::Empty,
            http.request.method = method,
            http.route = route.as_deref(),
            http.response.status_code = tracing::field::Empty,
        );
        if self.continues
            && let Some(trace) = only(request.headers(), "traceparent")
        {
            link::follow(&span, trace);
        }
        let mut measured = Measured {
            durations: self.durations.clone(),
            begun: Instant::now(),
            method,
            route,
            status: None,
        };
        let response = next.run(request).instrument(span.clone()).await;
        let status = response.status();
        measured.status = Some(status);
        span.record("http.response.status_code", status.as_u16());
        if status.is_server_error() {
            span.record("otel.status_code", "ERROR");
        }
        response
    }
}

fn only<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut all = headers.get_all(name).iter();
    let first = all.next()?;
    all.next().is_none().then_some(first)?.to_str().ok()
}

/// A client can send any word, and there would be a number for each.
fn known(method: &Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "OPTIONS" => "OPTIONS",
        "CONNECT" => "CONNECT",
        "TRACE" => "TRACE",
        _ => "_OTHER",
    }
}
