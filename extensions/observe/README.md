# ranvier-observe

OpenTelemetry (OTLP) export for Ranvier, with the workflow signals that a
general tracing tool cannot derive from spans. Everything is behind the `otlp`
feature; the facade exposes it as `ranvier::observe` with `features = ["otlp"]`.

## Install

Through the facade, as `ranvier::observe`:

```bash
cargo add ranvier --features otlp
```

Or the crate alone:

```bash
cargo add ranvier-observe --features otlp
```

## Key Components

- `otlp`: OTLP trace and metric pipelines (gRPC or HTTP/protobuf), sampling,
  remote-parent attachment, and shutdown that reports which signal failed.
- `workflow::OtelTraceContext`: put `TraceContextHandle::new(OtelTraceContext)`
  on the Bus. Each run records its W3C `traceparent` in its `Enter` event, and a
  resumed run links the spans of earlier runs of the same persisted trace.
- `workflow::WorkflowMetricsLayer`: a `tracing` layer that counts
  `ranvier.effect.unconfirmed` (`circuit`, `node`) and
  `ranvier.persistence.write.unconfirmed` (`operation`, `boundary`).
- `workflow::OpenTraceMonitor`: scans the store's open-workflow list on an
  interval and reports `ranvier.workflow.open` (`circuit`, `reason`) — the
  workflows a crashed process left open, which no span shows.
- `metrics::ProtectedMeterProvider` and `redaction`: bounded, policy-checked
  instruments and attribute redaction.

The runtime's `Circuit` span carries `ranvier.circuit`, `ranvier.trace_id`,
`ranvier.schematic.version`, `ranvier.resumed`, `ranvier.resume.from_step`,
`ranvier.persistence.report` and the outcome; `Node` spans carry
`ranvier.node`, `ranvier.step` and `ranvier.compensation`. Payload values are
never exported as attributes.

A process that dies during a run exports no span for that run. Workflows left
open by a crash are found through the persisted trace (the Inspector's open
workflow list and diagnosis), not through spans.

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
