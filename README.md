# Ranvier — Typed, Journaled Business Workflows in Rust

**Know how far a stopped workflow got, and act on it safely.**

Ranvier is a Rust library for writing multi-step business workflows as chains of typed steps,
journaling their execution, and — when a workflow stops — judging how far it got and acting on it
safely. Its thin HTTP ingress can serve one whole backend.

---

> Ranvier is a single-maintainer project. Security response is best-effort; see [SECURITY.md](docs/SECURITY.md).

**Current workspace: v0.55.0 release** — latest published: v0.55.0, 13 crates on [crates.io](https://crates.io/crates/ranvier)

- **v0.55**: shared approval stores for operator actions (PostgreSQL, Redis); `chrono` replaced by `time`; dependency majors (`redis` 1.x, `validator` 0.21); notices for what 0.56 removes (see [Deprecations](#deprecations-what-056-removes)).
- **v0.54**: operator actions — the persistence runbook's reconciliation procedures as atomic, revision-bound actions with dry run and second-person approval (Inspector, `ranvier ops act`, MCP `request_action`); per-principal Inspector credentials, with the shared token refused in production; workflow version separate from the Schematic format and stable node ids.
- **v0.53**: an operations layer for durable workflows — OTLP workflow signals (resume links, unconfirmed-effect and open-workflow metrics), the open-workflow list and read-only diagnosis (Inspector endpoints, `ranvier ops` with an MCP server), and `ranvier-observe` published; a smaller surface (12 examples, 24 guides, 3 CLI templates; `ranvier-test`, `ranvier-compliance` and the experimental modules deprecated).
- **v0.52**: durable execution with a versioned store format, typed resume from stored checkpoints, revision-bound interventions, Schematic 2.0 source metadata, and the Inspector state query and authenticated relay (see [CHANGELOG](docs/CHANGELOG.md))
- **v0.51**: production readiness hardening, runtime failure semantics, release gates, example/auth reference alignment, and the v0.50 validation surface
- **v0.50 candidate**: opt-in DTO validation for typed JSON ingress, `ValidatedJson<T>`, validated route helpers, and OpenAPI/Orval/Zod constraint guidance
- **v0.44**: route/guard introspection, guard-aware OpenAPI metadata, canonical WS/SSE reference apps, static asset boundary defer-by-evidence
- **v0.43**: `Bus::get_cloned()`, `BusHttpExt`, `json_outcome()`, `get_json_out`/`post_typed_json_out`, `Json<T>` IntoResponse
- **v0.42**: `try_outcome!` macro, `Outcome::from_result`/`and_then`/`map_fault`, `CorsGuard::permissive()`, `post_json`
- **v0.41**: Inspector Lineage + Merkle Audit
- **v0.40**: CI/coverage workflows
- **v0.39**: Panic safety, Inspector auth, `RateLimitGuard` TTL
- **v0.38**: `#[streaming_transition]` macro, `StreamingAxon`, CLI pattern templates

---

## When Ranvier Is the Right Choice

| Scenario | Ranvier? | Why |
|----------|----------|-----|
| Multi-step payment saga with rollback | **Yes** | `then_compensated()` — LIFO compensation on failure |
| KYC/AML cascade screening | **Yes** | Sequential fail-fast filter pipeline with audit trail |
| AI agent pipeline (classify → tool → execute) | **Yes** | Typed state progression across stages |
| CI diff of execution paths before deploy | **Yes** | Schematic extraction — diff without running code |
| Simple CRUD REST API | **No** | Axum or actix-web is simpler for basic CRUD |
| High-throughput proxy/gateway | **No** | Axum + Tower has less per-request overhead |
| Existing Axum app + complex workflow | **Both** | [Use Ranvier inside Axum handlers](https://ranvier.studio/docs/integration-axum) |

---

## Deprecations: what 0.56 removes

Announced in 0.55. Nothing changes in 0.55 itself, and no `#[deprecated]` attribute was added.
The [CHANGELOG](docs/CHANGELOG.md) lists every item with its replacement.

- **Guards** other than `AuthGuard` and `IdempotencyGuard`. In 0.56 `ranvier-http` accepts tower layers, and
  `tower-http` covers CORS, compression, body limits, request ids, security headers and access logs.
- **Crates:** `ranvier-guard` moves into `ranvier-http` (`ranvier_http::guard`); `ranvier-std` is removed.
- **`ranvier-http` features:** HTTP/3, htmx, askama templates, static file and SPA serving, multipart,
  WebSocket sessions and pagination.
- **Inspector development-time routes:** relay, breakpoints, `/debug/*`, quick view, live events, and route samples.
  The operations routes (open list, diagnosis, actions, approvals, state) stay.
- **VS Code extension:** supports Ranvier up to 0.55.

Streaming and SSE stay.

---

## Core Concepts

1. **Axon**: Explicit execution chain built from typed transitions.
2. **Schematic**: Static structural artifact extracted from Axon. It never executes runtime logic.
3. **Outcome**: Control-flow as data (`Next`, `Branch`, `Jump`, `Emit`, `Fault`).
4. **Ingress/Egress**: Protocol adapters at the boundary (HTTP lives here, not in core).
5. **Bus**: Typed resource container that stays explicit (no hidden injection).

---

## Pattern Examples

```bash
# Saga: reserve → charge → ship, with reverse compensation on failure
cargo run -p saga-compensation

# Triage: branch a decision on typed outcomes
cargo run -p triage-branching

# Durable workflow: checkpoint, crash, resume from the stored trace
cargo run -p persistence-recovery-demo
```

See the 12 maintained examples: [Examples Explorer](https://ranvier.studio/docs/examples-interactive)

---

## Quickstart

```bash
cargo add ranvier@0.55.0
cargo add tokio@1 --features macros,rt-multi-thread
```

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

Continue with the maintained `outcome-variants-demo`, `order-processing-demo`, and
`persistence-production-demo` workflows documented in the
[Quickstart](https://ranvier.studio/docs/quickstart). Then choose either native
`Ranvier::http()` ingress for a new workflow service or the
[Axum hybrid](https://ranvier.studio/docs/integration-axum) for an existing
Axum application.

After that stable path, the CLI can scaffold a new project from one of three
templates:

```bash
cargo install ranvier-cli
ranvier new my-app    --template minimal        # One route, one transition
ranvier new my-orders --template saga           # Saga compensation hooks
ranvier new my-svc    --template observability  # Structured tracing
```

---

## Using with Axum

Axum serves HTTP, Ranvier processes complex logic:

<!-- docs-snippet
use ranvier_core::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct OrderRequest { id: String }
#[ranvier_macros::transition]
async fn validate_order(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn reserve_inventory(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn release_inventory(input: OrderRequest) -> Outcome<(), String> {
    let _ = ();
    Outcome::next(())
}
#[ranvier_macros::transition]
async fn charge_payment(input: OrderRequest) -> Outcome<OrderRequest, String> {
    let _ = ();
    Outcome::next(input)
}
#[ranvier_macros::transition]
async fn refund_payment(input: OrderRequest) -> Outcome<(), String> {
    let _ = ();
    Outcome::next(())
}
#[ranvier_macros::transition]
async fn complete_order(input: OrderRequest) -> Outcome<serde_json::Value, String> {
    let _ = ();
    Outcome::next(serde_json::json!({ "id": input.id }))
}
fn _example() {
@@block@@
}
-->

```rust
use axum::{Router, Json, routing::post};
use ranvier_runtime::{Axon, ExecutionReport};
use ranvier_core::prelude::*;

async fn handle_order(Json(req): Json<OrderRequest>) -> Json<serde_json::Value> {
    let pipeline = Axon::typed::<OrderRequest, String>("order-saga")
        .with_saga_policy(SagaPolicy::Enabled)
        .then(validate_order)
        .then_compensated(reserve_inventory, release_inventory)
        .then_compensated(charge_payment, refund_payment)
        .then(complete_order);

    let mut bus = Bus::new();
    match pipeline.execute(req, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => Json(result),
        ExecutionReport::Unpersisted { result: Outcome::Fault(err), .. } => {
            Json(serde_json::json!({"error": err}))
        }
        _ => Json(serde_json::json!({"error": "unexpected"})),
    }
}

let app: Router = Router::new().route("/api/orders", post(handle_order));
```

Read the full guide: [Axum Integration](https://ranvier.studio/docs/integration-axum) | [Ranvier vs Axum](https://ranvier.studio/docs/ranvier-vs-axum)

---

## Philosophy

**Opinionated Core, Flexible Edges**

- **Opinionated Core**: Ranvier enforces Transition/Outcome/Bus/Schematic for internal architecture. This is what makes Ranvier, Ranvier.
- **Flexible Edges**: At boundaries, use any Rust tool — Tower, Axum, sqlx, diesel, redis. Integrate with the ecosystem you already know.

Read the full philosophy: [PHILOSOPHY.md](docs/PHILOSOPHY.md)

---

## Workspace Structure (13 crates)

1. `core/` — protocol-agnostic contracts (Transition, Outcome, Bus, Schematic)
2. `runtime/` — Axon execution engine, saga compensation, persistence
3. `http/` — Ingress/Egress adapter boundary (Hyper 1.0 native)
4. `std/` — standard transitions: utilities (deprecated, removed in 0.56)
5. `guard/` — 15 Guard nodes (13 are removed in 0.56; the crate then moves into `http/`)
6. `macros/` — `#[transition]`, `#[streaming_transition]`
7. `testing/` — TestBus, TestAxon, assertion macros (deprecated in 0.53)
8. `kit/` — facade crate (re-exports all as `ranvier`)
9. `extensions/inspector/` — runtime observability server
10. `extensions/audit/` — audit trail logging
11. `extensions/compliance/` — PII detection, data classification (deprecated in 0.53)
12. `extensions/openapi/` — OpenAPI spec generation
13. `extensions/observe/` — OTLP traces and metrics adapter (`ranvier::observe` with the `otlp` feature)
14. `examples/` — 12 maintained examples

---

**MSRV**: Rust `1.93.0` or newer (Edition 2024)

---

**Links**

- Website: https://ranvier.studio
- Docs: https://ranvier.studio/docs
- Crates.io: https://crates.io/crates/ranvier
- Examples: https://ranvier.studio/docs/examples-interactive
- GitHub Release: https://github.com/ranvier-rs/ranvier/releases
