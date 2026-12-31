//! What a collector gets.

use crate::{Observe, ObserveError, Telemetry};
use flate2::read::GzDecoder;
use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use opentelemetry_proto::tonic::common::v1::{KeyValue, any_value::Value};
use opentelemetry_proto::tonic::trace::v1::{Span, span::SpanKind, status::StatusCode};
use prost::Message;
use ranvier::{Client, Cx, Failure, Flow, Flows, MemoryStore, Retry, Runner, Workflow};
use std::collections::BTreeSet;
use std::future::pending;
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::{Dispatch, subscriber::DefaultGuard};
use tracing_subscriber::layer::SubscriberExt;

/// The head of a request and its body.
type Sent = (String, Vec<u8>);

#[derive(Clone, Default)]
struct Got(Arc<Mutex<Vec<Sent>>>);

/// Takes what is sent to it as a collector does, and keeps it.
struct Collector {
    /// With a slash at its end, as people write it.
    address: String,
    got: Got,
}

impl Collector {
    async fn new(status: u16) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let got = Got::default();
        let all = got.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(take(stream, all.clone(), status));
            }
        });
        Self { address, got }
    }

    fn of(&self, path: &str) -> Vec<Vec<u8>> {
        let got = self.got.0.lock().unwrap();
        let all = got.iter().filter(|(head, _)| head.contains(path));
        all.map(|(_, body)| body.clone()).collect()
    }

    fn spans(&self) -> Vec<Span> {
        let mut spans = Vec::new();
        for body in self.of("POST /v1/traces ") {
            let sent = ExportTraceServiceRequest::decode(&*body).unwrap();
            for all in sent.resource_spans {
                let scopes = all.scope_spans.into_iter();
                spans.extend(scopes.flat_map(|scope| scope.spans));
            }
        }
        spans
    }
}

/// One connection, with any number of requests.
///
/// A `status` other than 200 is the answer to the traces only.
async fn take(mut stream: TcpStream, got: Got, status: u16) {
    let mut all = Vec::new();
    loop {
        let end = loop {
            if let Some(end) = all.windows(4).position(|end| end == b"\r\n\r\n") {
                break end + 4;
            }
            if stream.read_buf(&mut all).await.unwrap_or(0) == 0 {
                return;
            }
        };
        let head = String::from_utf8(all[..end].to_vec()).unwrap();
        let head = head.to_lowercase().replacen("post", "POST", 1);
        let length = head.split("content-length: ").nth(1).unwrap();
        let length: usize = length.split("\r\n").next().unwrap().parse().unwrap();
        while all.len() < end + length {
            stream.read_buf(&mut all).await.unwrap();
        }
        let mut body = Vec::new();
        let sent = &all[end..end + length];
        GzDecoder::new(sent).read_to_end(&mut body).unwrap();
        let status = if head.contains("/v1/traces") {
            status
        } else {
            200
        };
        got.0.lock().unwrap().push((head, body));
        all.drain(..end + length);
        let answer = format!("HTTP/1.1 {status} So\r\ncontent-length: 0\r\n\r\n");
        stream.write_all(answer.as_bytes()).await.unwrap();
    }
}

fn text(all: &[KeyValue], name: &str) -> Option<String> {
    let one = all.iter().find(|one| one.key == name)?;
    match one.value.as_ref()?.value.as_ref()? {
        Value::StringValue(text) => Some(text.clone()),
        Value::IntValue(number) => Some(number.to_string()),
        Value::BoolValue(is) => Some(is.to_string()),
        _ => None,
    }
}

fn listen(telemetry: &Telemetry) -> DefaultGuard {
    // With only one subscriber, a test that has none decides for all that a span of the
    // library is of no interest. A service has one for the whole process.
    static MORE: LazyLock<[Dispatch; 2]> =
        LazyLock::new(|| [(); 2].map(|()| Dispatch::new(tracing_subscriber::registry())));
    LazyLock::force(&MORE);
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    tracing::subscriber::set_default(subscriber)
}

async fn pay(cx: Cx<()>, _: u32) -> Result<u32, Failure> {
    tracing::info!(password = "hunter2", card = "4711", "the card is charged");
    match cx.attempt() {
        1 => Err(Failure::temporary("the bank is busy")),
        _ => Ok(7),
    }
}

async fn ship(_: Cx<()>, _: u32) -> Result<u32, Failure> {
    Err(Failure::refused("nothing is there"))
}

fn order() -> Workflow<(), u32, u32> {
    Flow::new("order")
        .step("pay", pay)
        .retry(Retry::attempts(2))
        .step("ship", ship)
        .build()
}

/// Runs `o-1`, which fails.
async fn run(telemetry: &Telemetry) -> Client<MemoryStore> {
    let client = Client::new(MemoryStore::new());
    let runner = Runner::new(&client, (), Flows::new().with(order()));
    let request = tracing::info_span!("request", user_email = "ann@shop.example");
    {
        let _in = request.enter();
        tracing::info!(monotonic_counter.orders = 1, currency = "KRW");
        tracing::info!(monotonic_counter.logins = 1, session = "s-1");
    }
    let start = async { client.start(&order(), "o-1", &30).await.unwrap() };
    tracing::Instrument::instrument(start, request).await;
    tokio::spawn(runner.run(pending()));
    client.wait(&order(), "o-1").await.unwrap();
    telemetry.watch(&client);
    tokio::time::sleep(Duration::from_millis(50)).await;
    client
}

fn named<'a>(spans: &'a [Span], name: &str) -> Vec<&'a Span> {
    spans.iter().filter(|span| span.name == name).collect()
}

#[tokio::test]
async fn obs_001_an_execution_is_one_trace_and_a_failure_is_seen() {
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.header("x-key", "k-1").start().unwrap();
    let _listens = listen(&telemetry);
    let client = run(&telemetry).await;
    // Nobody is there who asks for it.
    client.start(&order(), "o-2", &30).await.unwrap();
    client.wait(&order(), "o-2").await.unwrap();
    telemetry.shutdown().await.unwrap();

    let body = &collector.of("/v1/traces")[0];
    let sent = ExportTraceServiceRequest::decode(&**body).unwrap();
    let resource = sent.resource_spans[0].resource.as_ref().unwrap();
    assert_eq!(
        text(&resource.attributes, "service.name").as_deref(),
        Some("shop")
    );
    let spans = collector.spans();
    let request = named(&spans, "request")[0];
    let own = |span: &&&Span| span.trace_id == request.trace_id;
    let pay = named(&spans, "order pay");
    let pay: Vec<_> = pay.iter().filter(own).collect();
    let said = |span: &Span, name: &str| text(&span.attributes, name).unwrap();
    assert_eq!(pay.len(), 2);
    for (attempt, outcome, status) in [
        ("1", "temporary", StatusCode::Error),
        ("2", "completed", StatusCode::Unset),
    ] {
        let one = pay.iter().find(|span| said(span, "attempt") == attempt);
        let one = one.unwrap();
        assert_eq!(one.parent_span_id, request.span_id);
        assert_eq!(said(one, "outcome"), outcome);
        assert_eq!(said(one, "execution"), "o-1");
        let is = one
            .status
            .as_ref()
            .map_or(StatusCode::Unset, |is| is.code());
        assert_eq!(is, status);
    }
    let ship = named(&spans, "order ship");
    let ship = ship.iter().find(own).unwrap();
    assert_eq!(said(ship, "outcome"), "refused");
    assert!(
        ship.status
            .as_ref()
            .is_none_or(|is| is.code() == StatusCode::Unset)
    );
    let end = named(&spans, "order failed");
    let end = end.iter().find(own).unwrap();
    assert_eq!(end.status.as_ref().unwrap().code(), StatusCode::Error);

    // The one that nobody asked for has a trace of its own, and only one.
    let start = named(&spans, "start");
    assert_eq!(start.len(), 1);
    let other = spans
        .iter()
        .filter(|span| span.trace_id != request.trace_id);
    let traces: BTreeSet<_> = other.map(|span| &span.trace_id).collect();
    assert_eq!(traces.into_iter().collect::<Vec<_>>(), [&start[0].trace_id]);

    let got = collector.got.0.lock().unwrap();
    assert!(got.iter().all(|(head, _)| head.contains("x-key: k-1")));
}

#[tokio::test]
async fn obs_001_what_a_step_starts_and_waits_for_belongs_to_its_trace() {
    async fn pay(_: Cx<()>, amount: u32) -> Result<u32, Failure> {
        Ok(amount)
    }
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.start().unwrap();
    let _listens = listen(&telemetry);
    let payment = Flow::new("payment").step("pay", pay).build();
    let order = Flow::new("order").child("payment", &payment).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(payment).with(order.clone());
    tokio::spawn(Runner::new(&client, (), flows).run(pending()));
    client.start(&order, "o-1", &30).await.unwrap();
    client.wait(&order, "o-1").await.unwrap();
    telemetry.shutdown().await.unwrap();
    let spans = collector.spans();
    assert_eq!(named(&spans, "payment pay").len(), 1);
    let traces: BTreeSet<_> = spans.iter().map(|span| &span.trace_id).collect();
    assert_eq!(traces.len(), 1, "{spans:?}");
}

#[tokio::test]
async fn obs_004_what_is_hidden_does_not_leave_the_process() {
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.hide(["card"]).start().unwrap();
    let _listens = listen(&telemetry);
    run(&telemetry).await;
    telemetry.shutdown().await.unwrap();
    let all = collector.spans();
    let request = named(&all, "request")[0];
    let email = text(&request.attributes, "user_email");
    assert_eq!(email.as_deref(), Some("[REDACTED]"));
    let event = &named(&all, "order pay")[0].events[0];
    assert_eq!(event.name, "the card is charged");
    for name in ["password", "card"] {
        let value = text(&event.attributes, name);
        assert_eq!(value.as_deref(), Some("[REDACTED]"));
    }
    let bodies = [collector.of("/v1/traces"), collector.of("/v1/metrics")].concat();
    for secret in ["hunter2", "4711", "ann@shop.example", "s-1"] {
        let secret = secret.as_bytes();
        let is_there = |body: &Vec<u8>| body.windows(secret.len()).any(|it| it == secret);
        assert!(!bodies.iter().any(is_there), "{secret:?}");
    }
}

#[tokio::test]
async fn obs_005_the_numbers_are_sent_and_can_be_asked_for() {
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.attribute("team", "red").start().unwrap();
    let _listens = listen(&telemetry);
    run(&telemetry).await;
    let text_now = telemetry.prometheus();
    telemetry.shutdown().await.unwrap();

    let has = |parts: &[&str], value: &str| {
        let mut lines = text_now.lines();
        lines.any(|line| {
            parts.iter().all(|part| line.contains(part)) && line.ends_with(&format!(" {value}"))
        })
    };
    let counts = "ranvier_step_duration_seconds_count{";
    let of = |step, outcome| {
        [
            counts,
            r#"workflow="order""#,
            r#"undo="false""#,
            step,
            outcome,
        ]
    };
    assert!(
        has(&of(r#"step="pay""#, r#"outcome="temporary""#), "1"),
        "{text_now}"
    );
    assert!(has(&of(r#"step="pay""#, r#"outcome="completed""#), "1"));
    assert!(has(&of(r#"step="ship""#, r#"outcome="refused""#), "1"));
    assert!(has(
        &["ranvier_execution_ended_total{", r#"state="failed""#],
        "1"
    ));
    assert!(has(&["orders_total{", r#"currency="KRW""#], "1"));
    assert!(has(
        &["target_info{", r#"team="red""#, r#"service_name="shop""#],
        "1"
    ));
    // A number with a label that is hidden is not one at all.
    assert!(!text_now.contains("logins"));

    let sent = &collector.of("POST /v1/metrics ")[0];
    let sent = ExportMetricsServiceRequest::decode(&**sent).unwrap();
    let all = &sent.resource_metrics[0];
    let resource = &all.resource.as_ref().unwrap().attributes;
    assert_eq!(text(resource, "service.name").as_deref(), Some("shop"));
    assert_eq!(text(resource, "team").as_deref(), Some("red"));
    assert!(text(resource, "service.instance.id").is_some());
    let names = all.scope_metrics.iter().flat_map(|scope| &scope.metrics);
    let names: BTreeSet<_> = names.map(|metric| metric.name.as_str()).collect();
    assert!(names.contains("ranvier.step.duration"), "{names:?}");
    assert!(names.contains("orders"), "{names:?}");
}

#[tokio::test]
async fn obs_005_an_undo_a_lane_and_a_panic() {
    async fn same(_: Cx<()>, value: u32) -> Result<u32, Failure> {
        Ok(value)
    }
    async fn undo(_: Cx<()>, _: u32, _: u32) -> Result<(), Failure> {
        Ok(())
    }
    async fn refuse(_: Cx<()>, _: (u32, u32)) -> Result<u32, Failure> {
        Err(Failure::refused("no"))
    }
    async fn panics(_: Cx<()>, _: u32) -> Result<u32, Failure> {
        panic!("a bug")
    }
    let telemetry = Observe::new("shop").start().unwrap();
    let _listens = listen(&telemetry);
    let lanes = Flow::new("lanes")
        .step("first", same)
        .undo(undo)
        .all(
            "both",
            (
                Flow::new("left").step("a", same).build(),
                Flow::new("right").step("b", same).build(),
            ),
        )
        .step("last", refuse)
        .build();
    let bug = Flow::new("bug").step("c", panics).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(lanes.clone()).with(bug.clone());
    tokio::spawn(Runner::new(&client, (), flows).run(pending()));
    client.start(&lanes, "l", &1).await.unwrap();
    client.wait(&lanes, "l").await.unwrap();
    client.start(&bug, "b", &1).await.unwrap();
    client.wait(&bug, "b").await.unwrap();
    let text = telemetry.prometheus();
    let is = |parts: &[&str]| {
        let mut lines = text.lines();
        lines.any(|line| line.contains("_count{") && parts.iter().all(|part| line.contains(part)))
    };
    assert!(is(&[r#"step="first""#, r#"undo="true""#]), "{text}");
    assert!(is(&[r#"step="a""#, r#"workflow="lanes""#]), "{text}");
    assert!(is(&[r#"step="c""#, r#"outcome="unknown""#]), "{text}");
    // In seconds.
    let sums = text
        .lines()
        .filter(|line| line.contains("duration_seconds_sum{"));
    let sums = sums.map(|line| line.rsplit(' ').next().unwrap().parse::<f64>().unwrap());
    assert!(sums.clone().count() > 3 && sums.fold(0.0, f64::max) < 0.5);
}

#[tokio::test(start_paused = true)]
async fn obs_006_many_are_counted_and_too_many_are_not() {
    let order = order();
    let client = Client::new(MemoryStore::new());
    let telemetry = Observe::new("shop").start().unwrap();
    let start = async |from: u32, to: u32| {
        for number in from..to {
            client
                .start(&order, &format!("o-{number}"), &30)
                .await
                .unwrap();
        }
        tokio::time::sleep(Duration::from_secs(61)).await;
    };
    start(0, 501).await;
    telemetry.watch(&client);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let ends = |count: u32| {
        let text = telemetry.prometheus();
        let mut lines = text.lines();
        lines.any(|line| line.contains("_late{") && line.ends_with(&format!(" {count}")))
    };
    assert!(ends(501), "{}", telemetry.prometheus());
    start(501, 5_600).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert!(ends(5_000), "{}", telemetry.prometheus());
}

#[tokio::test(start_paused = true)]
async fn obs_006_what_waits_is_counted_every_minute() {
    async fn pay(_: Cx<()>, _: u32) -> Result<u32, Failure> {
        Err(Failure::unknown("the bank did not answer"))
    }
    let (refund, order) = (Flow::new("refund").step("pay", pay).build(), order());
    let client = Client::new(MemoryStore::new());
    let runner = Runner::new(&client, (), Flows::new().with(refund.clone()));
    tokio::spawn(runner.run(pending()));
    for id in ["r-1", "r-2"] {
        client.start(&refund, id, &30).await.unwrap();
        client.wait(&refund, id).await.unwrap();
    }
    // Nobody runs these.
    client.start(&order, "o-1", &30).await.unwrap();

    let telemetry = Observe::new("shop").start().unwrap();
    telemetry.watch(&client);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let is = |what: &str, workflow: &str, count: u32| {
        let text = telemetry.prometheus();
        let (name, workflow) = (format!("{what}{{"), format!("workflow=\"{workflow}\""));
        let mut lines = text.lines();
        lines.any(|line| {
            line.starts_with(&name)
                && line.contains(&workflow)
                && line.ends_with(&format!(" {count}"))
        })
    };
    assert!(is("ranvier_execution_held", "refund", 2));
    assert!(!telemetry.prometheus().contains("ranvier_execution_late{"));
    tokio::time::sleep(Duration::from_secs(121)).await;
    assert!(is("ranvier_execution_late", "order", 1));

    for id in ["r-1", "r-2"] {
        let revision = client.explain(id).await.unwrap().summary.revision;
        let close = ranvier::Action::Close;
        let kim = client.by(ranvier::Caller::new("kim"));
        kim.act(id, revision, close, "paid by hand").await.unwrap();
        let lee = client.by(ranvier::Caller::new("lee"));
        let approve = ranvier::Action::Approve;
        lee.act(id, revision + 1, approve, "").await.unwrap();
    }
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert!(is("ranvier_execution_held", "refund", 0));
    telemetry.shutdown().await.unwrap();
}

#[tokio::test]
async fn obs_007_the_service_runs_without_its_collector() {
    let collector = Collector::new(400).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.start().unwrap();
    let _listens = listen(&telemetry);
    run(&telemetry).await;
    let lost = telemetry.shutdown().await;
    assert!(matches!(lost, Err(ObserveError::Lost(_))), "{lost:?}");
}

#[tokio::test]
async fn obs_005_the_numbers_are_sent_as_often_as_it_says() {
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.every(Duration::from_millis(50)).start().unwrap();
    let _listens = listen(&telemetry);
    tracing::info!(counter.a = 1);
    // What the library that sends says of itself would be sent, and so on.
    tracing::info!(target: "opentelemetry-otlp", { counter.b = 1 }, "sent");
    tracing::info_span!(target: "opentelemetry_sdk", "sends").in_scope(|| {});
    // A slow machine takes longer than 50 ms for each, but far less than the usual minute.
    let three = async {
        while collector.of("/v1/metrics").len() < 3 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let three = tokio::time::timeout(Duration::from_secs(20), three).await;
    three.expect("the metrics are sent again and again");
    let text = telemetry.prometheus();
    assert!(text.contains("\na{") && !text.contains("\nb{"), "{text}");
    telemetry.shutdown().await.unwrap();
    assert!(collector.spans().is_empty());
}

#[tokio::test(start_paused = true)]
async fn obs_006_nobody_counts_after_the_end() {
    let client = Client::new(MemoryStore::new());
    for ends in [true, false] {
        let telemetry = Observe::new("shop").start().unwrap();
        telemetry.watch(&client);
        let tasks = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(tasks(), 1);
        if ends {
            telemetry.shutdown().await.unwrap();
        } else {
            drop(telemetry);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(tasks(), 0);
    }
}

#[tokio::test]
async fn obs_002_only_a_share_of_the_traces_is_kept_and_all_is_counted() {
    let collector = Collector::new(200).await;
    let telemetry = Observe::new("shop").send_to(&collector.address);
    let telemetry = telemetry.share_of_traces(0.0).start().unwrap();
    let _listens = listen(&telemetry);
    run(&telemetry).await;
    assert!(telemetry.prometheus().contains(r#"step="pay""#));
    telemetry.shutdown().await.unwrap();
    assert_eq!(collector.spans(), []);
}

#[test]
fn obs_008_settings_that_make_no_sense() {
    let on = |observe: Observe| observe.start().map(|_| ()).unwrap_err();
    let shop = || Observe::new("shop");
    assert!(matches!(on(Observe::new(" ")), ObserveError::Service));
    for bad in [
        "",
        "collector:4318",
        "ftp://collector",
        "http://",
        "http://kim:secret@collector",
        "http://collector?key=secret",
        "http://collector#secret",
        " http://collector",
    ] {
        let error = on(shop().send_to(bad));
        assert!(matches!(error, ObserveError::Address), "{bad:?}");
        assert!(!error.to_string().contains("secret"));
    }
    for share in [-0.1, 1.1, f64::NAN] {
        assert!(matches!(
            on(shop().share_of_traces(share)),
            ObserveError::Share
        ));
    }
    assert!(matches!(
        on(shop().every(Duration::ZERO)),
        ObserveError::Every
    ));
    for (name, value) in [("a b", "c"), ("authorization", "a secret\n")] {
        let shop = shop().header(name, value);
        assert!(!format!("{shop:?}").contains("secret"));
        let error = on(shop);
        assert!(matches!(&error, ObserveError::Header(it) if it == name));
        assert!(!error.to_string().contains("secret"));
    }
}

#[cfg(feature = "http")]
mod requests {
    use super::*;
    use ranvier_http::http::{Request, StatusCode as Status};
    use ranvier_http::{Body, Endpoint, Problem, Routes};

    const TRACE: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

    async fn ask(endpoint: &Endpoint, method: &str, path: &str) -> Status {
        let request = Request::builder().method(method).uri(path);
        let request = request.header("traceparent", format!("00-{TRACE}-00f067aa0ba902b7-01"));
        let request = request.body(Body::empty()).unwrap();
        endpoint.ask(request).await.status()
    }

    #[tokio::test]
    async fn obs_009_a_request_is_a_span_and_a_number() {
        async fn read() -> &'static str {
            tracing::info!("it is read");
            "read"
        }
        async fn fail() -> Problem {
            Problem::new(502, "the bank does not answer")
        }
        let collector = Collector::new(200).await;
        let telemetry = Observe::new("shop").send_to(&collector.address);
        let telemetry = telemetry.start().unwrap();
        let _listens = listen(&telemetry);
        let routes = || {
            Routes::<()>::new()
                .get("/orders/{id}", read)
                .get("/bad", fail)
        };
        let own: Endpoint = routes().policy(telemetry.requests()).into();
        assert_eq!(ask(&own, "GET", "/orders/1").await, 200);
        assert_eq!(ask(&own, "GET", "/bad").await, 502);
        assert_eq!(ask(&own, "BREW", "/coffee").await, 404);
        let inner = telemetry.requests().from_other_services();
        let inner: Endpoint = routes().policy(inner).into();
        // Nobody knows which one is meant.
        let two = Request::builder().uri("/orders/3");
        let trace = format!("00-{TRACE}-00f067aa0ba902b7-01");
        let two = two
            .header("traceparent", &trace)
            .header("traceparent", &trace);
        inner.ask(two.body(Body::empty()).unwrap()).await;
        ask(&inner, "GET", "/orders/2").await;
        let text_now = telemetry.prometheus();
        telemetry.shutdown().await.unwrap();

        let spans = collector.spans();
        let reads = named(&spans, "GET /orders/{id}");
        assert_eq!(reads.len(), 3);
        assert_eq!(reads[0].kind(), SpanKind::Server);
        assert_eq!(reads[0].events[0].name, "it is read");
        let status = text(&reads[0].attributes, "http.response.status_code");
        assert_eq!(status.as_deref(), Some("200"));
        let trace = |span: &Span| {
            let bytes = span.trace_id.iter();
            bytes.map(|byte| format!("{byte:02x}")).collect::<String>()
        };
        // Only whoever is said to be one of us decides about the trace.
        assert_ne!(trace(reads[0]), TRACE);
        assert_ne!(trace(reads[1]), TRACE);
        assert_eq!(trace(reads[2]), TRACE);
        let bad = named(&spans, "GET /bad")[0].status.as_ref().unwrap();
        assert_eq!(bad.code(), StatusCode::Error);
        assert_eq!(named(&spans, "_OTHER").len(), 1);

        let is = |parts: &[&str]| {
            let mut lines = text_now.lines();
            lines.any(|line| {
                line.starts_with("http_server_request_duration_seconds_count{")
                    && parts.iter().all(|part| line.contains(part))
            })
        };
        assert!(
            is(&[r#"http_route="/orders/{id}""#, r#"status_code="200""#]),
            "{text_now}"
        );
        assert!(is(&[r#"method="_OTHER""#, r#"status_code="404""#]));
        assert!(!text_now.contains("coffee"));
    }

    #[tokio::test]
    async fn obs_009_a_request_that_nobody_waits_for_is_counted() {
        async fn read() -> &'static str {
            pending().await
        }
        let telemetry = Observe::new("shop").start().unwrap();
        let routes = Routes::<()>::new().get("/slow", read);
        let routes: Endpoint = routes.policy(telemetry.requests()).into();
        let limit = Duration::from_millis(20);
        let answer = tokio::time::timeout(limit, ask(&routes, "GET", "/slow")).await;
        assert!(answer.is_err());
        assert!(telemetry.prometheus().contains(r#"error_type="gone""#));
    }
}
