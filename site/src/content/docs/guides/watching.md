---
title: Logs, traces, and metrics
description: Send traces and metrics of executions to an OpenTelemetry collector, or let Prometheus scrape them
---

`ranvier-observe` exports traces and metrics of your executions. Each execution is one trace, from the request that
started it to its last step, even if that step runs days later in another process.

```rust title="examples/operate/src/service.rs" items="telemetry"
/// The logs of the service, together with its traces and metrics.
fn telemetry() -> Result<Telemetry> {
    let mut observe = Observe::new("refunds").hide(["account"]);
    if let Ok(collector) = std::env::var("COLLECTOR") {
        observe = observe.send_to(collector);
    }
    let telemetry = observe.start()?;
    let log = tracing_subscriber::fmt::layer().with_filter(LevelFilter::INFO);
    let all = tracing_subscriber::registry().with(log);
    all.with(telemetry.layer().with_filter(LevelFilter::INFO))
        .try_init()?;
    Ok(telemetry)
}
```

`send_to` is the address of a collector that accepts OTLP over HTTP. Without it, nothing is sent out of the process, and
the metrics are available only for [Prometheus to scrape](#prometheus). Add the [layer](https://docs.rs/tracing-subscriber)
to the subscriber you already have; it sees only what that subscriber's filter lets through. At level `INFO`, that
includes everything listed below.

Call `telemetry.shutdown()` after your [`Service`](/guides/running/) has stopped, to send whatever is still buffered. If
the collector does not respond, the service keeps running normally, and its log shows what could not be sent.

## Spans and metrics

| Span | Description |
|---|---|
| `refund pay` | One attempt at the step `pay` of the workflow `refund`, or at its undo, with the attributes `execution`, `attempt`, and `outcome` |
| `refund completed` | The end of the execution; for other end states, `refund failed` and so on |
| `GET /orders/{id}` | An HTTP request; see [below](#http-requests) |

Whatever your step does is nested in its span: a `tracing::info!` inside it, or a call through a client that creates its
own spans. An attempt that failed temporarily, or whose outcome is unknown, is marked as an error. A refusal is an
expected outcome, not an error.

| Metric | Labels | Description |
|---|---|---|
| `ranvier.step.duration` | `workflow`, `step`, `undo`, `outcome` | How long attempts took, in seconds, and how many there were |
| `ranvier.execution.ended` | `workflow`, `state` | Executions that a runner has finished |
| `ranvier.execution.held` | `workflow` | Executions that [wait for an operator](/guides/stopped/) |
| `ranvier.execution.late` | `workflow` | Executions that have been ready to continue for over a minute without any runner picking them up |

The last two exist only after you call `telemetry.watch(&client)`, which counts them in the store every minute. Every
process that does this reports the same numbers, so aggregate with the maximum, not the sum. If you set up only two
alerts, make them these: `held` above 0 for longer than your team needs to respond, and `late` above 0.

For your own metrics, `tracing` is all you need:

```rust title="examples/operate/src/service.rs" items="tell"
async fn tell(_: Cx<()>, payment: String) -> std::result::Result<String, Failure> {
    tracing::info!(monotonic_counter.letters = 1, language = "en");
    Ok(format!("we have sent it back: {payment}"))
}
```

The field prefix sets the metric type: `monotonic_counter.` for values that only increase, `counter.`, `gauge.`, and
`histogram.`. The other fields become labels. Use only fields with few distinct values, never an ID.

## Trace sampling

`share_of_traces(0.1)` keeps one trace in ten, and each kept trace is complete. Metrics still count everything.

## Hiding sensitive values

Any field whose name contains `password`, `secret`, `token`, `authorization`, `cookie`, `session`, `api_key`,
`credit_card`, `ssn`, `email`, `phone`, or a few similar words has its value redacted, however the name is written.
`hide` adds words of your own. A metric with such a label is not recorded at all.

Only field names are checked, not message text. `tracing::error!("cannot charge {card}")` exposes the card number, both
in your telemetry and in your log. Write `tracing::error!(card, "cannot charge it")` instead.

## HTTP requests

With the `http` feature, `Routes::policy(telemetry.requests())` creates a span for each request and measures its duration.
Apply it around all your routes.

An execution that is started during a request belongs to that request's trace. If only your own services call this one,
use `telemetry.requests().from_other_services()` to continue the traces they send. Do not do this for public endpoints:
anyone who can send that header decides which traces you keep.

The metric is `http.server.request.duration`, labeled with the method, the route, and the status.

## Prometheus

`telemetry.prometheus()` returns the metrics in the text format that Prometheus reads. Pass it to `Inspector::metrics`, and
the [operations API](/guides/operators/) serves it at `/metrics`. Like every endpoint there, it requires a credential:

```yaml
scrape_configs:
  - job_name: refunds
    authorization: { credentials_file: /run/secrets/prometheus }
    static_configs: [{ targets: ["refunds:9090"] }]
```

That credential needs no role, but it must have `all_tenants`.
