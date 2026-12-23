# ranvier

Ranvier is a Rust library for writing multi-step business workflows as chains of typed steps,
journaling their execution, and — when a workflow stops — judging how far it got and acting on it
safely. Its thin HTTP ingress can serve one whole backend.

This crate is the facade entry point that re-exports the core, runtime, and HTTP ingress layers.

## Install

```bash
cargo add ranvier@0.54.0
cargo add tokio@1 --features macros,rt-multi-thread
```

## Quick Start (crates.io 0.54.0)

```rust
use ranvier::prelude::*;
use ranvier::runtime::ClosureTransition;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let hello = Axon::<(), (), String>::new("hello").then(ClosureTransition::new(
        "greet",
        |_input: (), _bus: &mut Bus| Outcome::next("Hello, Ranvier!".to_string()),
    ));

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .route("/", hello)
        .run(())
        .await?;

    Ok(())
}
```

## Notes

- `Ranvier::http()` is an **Ingress Builder**, not a web server.
- Core contracts stay protocol-agnostic. HTTP semantics live in the adapter layer.

## Features

Default features include the HTTP ingress adapter, std nodes, and Guard.
To slim down dependencies:

```toml
ranvier = { version = "0.54.0", default-features = false }
```

You can enable features explicitly:

```toml
ranvier = { version = "0.54.0", features = ["http", "std"] }
```

Since 0.52 the facade re-exports `#[transition]` and `#[streaming_transition]`
through `ranvier::prelude::*` and has a `schema` feature, so macro schema
metadata needs no direct Ranvier subcrate dependency:

```toml
ranvier = { version = "0.54.0", features = ["http", "std", "schema"] }
```

```rust
use ranvier::prelude::*;

#[transition(schema)]
async fn echo(input: String, _resources: &(), _bus: &mut Bus) -> Outcome<String, String> {
    Outcome::next(input)
}
```

Each transition input whose schema is derived must implement
`schemars::JsonSchema` (add `schemars = { version = "1", features = ["derive"] }`
for your own input types). The `tests/compile/facade-only` and
`tests/compile/facade-schema-attribute` contracts verify this facade-only use.

## Crates (13 publishable product crates, v0.54.0)

| Tier | Crate | Purpose |
|------|-------|---------|
| T0 | `ranvier-core` | Kernel: Transition, Outcome, Bus, Schematic, iam, tenant |
| T0 | `ranvier-macros` | Proc macros: `#[transition]` attribute |
| T1 | `ranvier-guard` | Request and decision-boundary policy guards (deprecated in 0.55; `AuthGuard` and `IdempotencyGuard` move to `ranvier-http` in 0.56) |
| T1 | `ranvier-audit` | Audit trail persistence |
| T1 | `ranvier-compliance` | Regulatory compliance checks (deprecated in 0.53) |
| T1 | `ranvier-inspector` | Schema registry + relay API |
| T1 | `ranvier-std` | Standard library: Filter, Switch, Log, etc. (deprecated in 0.55) |
| T2 | `ranvier-runtime` | Async Axon execution engine |
| T3 | `ranvier-http` | Hyper 1.0 native HTTP ingress adapter |
| T4 | `ranvier-openapi` | OpenAPI spec generation |
| T3 | `ranvier-observe` | OTLP export and workflow signals (feature `otlp`) |
| T4 | `ranvier-test` | Axon and transition test support (deprecated in 0.53) |
| T5 | `ranvier` | Facade crate (this crate) |

13 wrapper crates were removed in v0.28.0. Use external libraries directly
with Transition-pattern examples.

## Examples

- [`hello-world`](../examples/hello-world/) — workspace-native HTTP ingress baseline;
  external applications use the equivalent `ranvier` facade imports shown above

The facade-only compile contract at `tests/compile/facade-only` verifies that
`use ranvier::prelude::*` supplies the candidate transition, resource, Axon,
Outcome, Bus, native HTTP, and raw-service hybrid entry points without direct
Ranvier subcrate dependencies.

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
