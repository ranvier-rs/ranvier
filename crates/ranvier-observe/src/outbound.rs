//! The last thing that sees a span before it leaves the process.

use crate::hide::Hide;
use opentelemetry::KeyValue;
use opentelemetry::trace::Status;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SpanData, SpanExporter};
use std::time::Duration;

#[derive(Debug)]
pub(crate) struct Outbound<E> {
    pub(crate) way: E,
    pub(crate) hide: Hide,
}

impl<E> Outbound<E> {
    fn prepare(&self, span: &mut SpanData) {
        self.hide.clean(&mut span.attributes);
        for event in &mut span.events.events {
            self.hide.clean(&mut event.attributes);
        }
        for link in &mut span.links.links {
            self.hide.clean(&mut link.attributes);
        }
        let is_open = span.status == Status::Unset;
        if let Some(what) = failure(&span.attributes).filter(|_| is_open) {
            span.status = Status::error(what);
        }
    }
}

/// What went wrong, if this is an attempt or an end of the library. A refusal is an answer.
fn failure(attributes: &[KeyValue]) -> Option<String> {
    let of = |name: &str| {
        let mut all = attributes.iter();
        all.find(|one| one.key.as_str() == name)
            .map(|one| one.value.as_str().into_owned())
    };
    of("execution").and(of("workflow"))?;
    let what = of("outcome").or(of("state"))?;
    ["temporary", "unknown", "failed"]
        .contains(&what.as_str())
        .then_some(what)
}

impl<E: SpanExporter> SpanExporter for Outbound<E> {
    fn export(&self, mut batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
        for span in &mut batch {
            self.prepare(span);
        }
        self.way.export(batch)
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.way.shutdown_with_timeout(timeout)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.way.force_flush()
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.way.set_resource(resource);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry::InstrumentationScope;
    use opentelemetry::trace::{Link, SpanContext, SpanId, SpanKind};
    use opentelemetry_sdk::error::OTelSdkError;
    use opentelemetry_sdk::trace::{SpanEvents, SpanLinks};
    use std::sync::Mutex;
    use std::time::SystemTime;

    /// Says that everything went wrong, so that it is seen that it was asked.
    #[derive(Debug, Default)]
    struct Way {
        got: Mutex<Vec<SpanData>>,
        service: String,
    }

    impl SpanExporter for Way {
        async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
            self.got.lock().unwrap().extend(batch);
            Ok(())
        }

        fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
            Err(OTelSdkError::Timeout(timeout))
        }

        fn force_flush(&self) -> OTelSdkResult {
            Err(OTelSdkError::AlreadyShutdown)
        }

        fn set_resource(&mut self, resource: &Resource) {
            let name = resource.get(&"service.name".into()).unwrap();
            self.service = name.to_string();
        }
    }

    fn span(attributes: &[(&'static str, &'static str)], status: Status) -> SpanData {
        let link = vec![KeyValue::new("token", "t-1")];
        let mut links = SpanLinks::default();
        links.links = vec![Link::new(SpanContext::empty_context(), link, 0)];
        let attributes = attributes.iter();
        SpanData {
            span_context: SpanContext::empty_context(),
            parent_span_id: SpanId::INVALID,
            parent_span_is_remote: false,
            span_kind: SpanKind::Internal,
            name: "a".into(),
            start_time: SystemTime::now(),
            end_time: SystemTime::now(),
            attributes: attributes.map(|(k, v)| KeyValue::new(*k, *v)).collect(),
            dropped_attributes_count: 0,
            events: SpanEvents::default(),
            links,
            status,
            instrumentation_scope: InstrumentationScope::default(),
        }
    }

    #[tokio::test]
    async fn obs_001_what_is_an_error() {
        let way = Way::default();
        let hide = Hide::new(&[]);
        let outbound = Outbound { way, hide };
        let own = |more| [("execution", "e"), ("workflow", "w"), more];
        let said = Status::error("they say so");
        let all = vec![
            span(&own(("outcome", "temporary")), Status::Unset),
            span(&own(("outcome", "unknown")), said.clone()),
            span(&own(("outcome", "refused")), Status::Unset),
            span(&own(("state", "failed")), Status::Unset),
            // Of somebody else, who may mean something else by it.
            span(&[("outcome", "failed")], Status::Unset),
        ];
        outbound.export(all).await.unwrap();
        let got = outbound.way.got.lock().unwrap();
        let status: Vec<_> = got.iter().map(|span| span.status.clone()).collect();
        let expected = [
            Status::error("temporary"),
            said,
            Status::Unset,
            Status::error("failed"),
            Status::Unset,
        ];
        assert_eq!(status, expected);
        let hidden = KeyValue::new("token", "[REDACTED]");
        assert_eq!(got[0].links.links[0].attributes, [hidden]);
    }

    #[test]
    fn obs_007_the_rest_goes_on_to_whoever_sends() {
        let (way, hide) = (Way::default(), Hide::new(&[]));
        let mut outbound = Outbound { way, hide };
        let resource = Resource::builder_empty().with_service_name("shop").build();
        outbound.set_resource(&resource);
        assert_eq!(outbound.way.service, "shop");
        assert!(outbound.force_flush().is_err());
        assert!(outbound.shutdown_with_timeout(Duration::ZERO).is_err());
    }
}
