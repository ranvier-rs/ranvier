---
title: Seeing how it goes
description: Traces and metrics of executions, for an OpenTelemetry collector or for Prometheus
sidebar:
  order: 13
---

`ranvier-observe` tells the outside how your executions go. An execution is one trace, from the request that started it
to its last step, also if that runs days later in another process.

```rust title="examples/operate/src/service.rs" items="telemetry"
/// The log of the service, and next to it the traces and numbers.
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

`send_to` is the address of a collector that takes OTLP over HTTP. Without it nothing leaves the process, and the
metrics are there for [whoever asks](#prometheus). You give the [layer](https://docs.rs/tracing-subscriber) to the
subscriber you have already, and it sees what that lets through: with the level `INFO` that is everything below.

Call `telemetry.shutdown()` after your [`Service`](/guides/running/) has ended. It sends what is left. If the collector
does not answer, the service runs as if nothing were wrong, and its log says what could not be sent.

## What you see

| Span | |
|---|---|
| `refund pay` | An attempt at the step `pay` of the workflow `refund`, or at its undo, with `execution`, `attempt` and `outcome` |
| `refund completed` | The end of the execution, or `refund failed` and so on |
| `GET /orders/{id}` | A request, see [below](#requests) |

What your step does is inside of its span: `tracing::info!` in it, or the call of a client that makes spans of its own.
An attempt that failed for now or did not say what happened is marked as an error. A refusal is an answer, and is not.

| Metric | With | |
|---|---|---|
| `ranvier.step.duration` | `workflow`, `step`, `undo`, `outcome` | How long the attempts took, in seconds, and how many there were |
| `ranvier.execution.ended` | `workflow`, `state` | Executions that a runner has brought to an end |
| `ranvier.execution.held` | `workflow` | Those that [wait for a person](/guides/stopped/) |
| `ranvier.execution.late` | `workflow` | Those that could go on for a minute, and no runner does |

The last two are there after `telemetry.watch(&client)`, which counts them in the store every minute. Every process that
does this has the same numbers, so look at the largest one and not at the sum. If you make alerts of two things, take
these: `held` more than 0 for longer than your people need, and `late` more than 0.

Your own numbers need nothing else than `tracing`:

```rust title="examples/operate/src/service.rs" items="tell"
async fn tell(_: Cx<()>, payment: String) -> std::result::Result<String, Failure> {
    tracing::info!(monotonic_counter.letters = 1, language = "en");
    Ok(format!("we have sent it back: {payment}"))
}
```

The prefixes are `monotonic_counter.` for what only grows, `counter.`, `gauge.` and `histogram.`. The other fields are
the labels: take only what has few values, never an id.

## Only some of the traces

`share_of_traces(0.1)` keeps one of ten, each of them as a whole. The metrics count everything.

## What does not leave the process

The value of everything whose name has `password`, `secret`, `token`, `authorization`, `cookie`, `session`, `api_key`,
`credit_card`, `ssn`, `email`, `phone` and a few more in it is replaced, however the name is written. `hide` adds words
of your own. A number with such a label is not counted at all.

It looks at the names and not at the texts. `tracing::error!("cannot charge {card}")` tells everybody the card, here and
in your log. Write `tracing::error!(card, "cannot charge it")`.

## Requests

With the feature `http`, `Routes::policy(telemetry.requests())` makes a span of each request and measures it. Put it
around all your routes.

An execution that is started in a request belongs to its trace. If only your own services ask this one, let
`telemetry.requests().from_other_services()` go on with the trace they send along. Do not do that for everybody:
whoever can send that header decides which traces you keep.

The metric is `http.server.request.duration`, with the method, the route and the status.

## Prometheus

`telemetry.prometheus()` is a text that Prometheus can read. The [operations API](/guides/operators/) has it at
`/metrics`, if you give it to `Inspector::metrics`. It wants a credential, as everything there does:

```yaml
scrape_configs:
  - job_name: refunds
    authorization: { credentials_file: /run/secrets/prometheus }
    static_configs: [{ targets: ["refunds:9090"] }]
```

Its credential needs no role, and `all_tenants`.
