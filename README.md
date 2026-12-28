# Ranvier — Typed, Journaled Business Workflows in Rust

**Know how far a stopped workflow got, and act on it safely.**

Ranvier is a Rust library for writing multi-step business workflows as chains of typed steps,
journaling their execution, and — when a workflow stops — judging how far it got and acting on it
safely. Its thin HTTP ingress can serve an entire backend.

---

> Ranvier is a single-maintainer project. Security response is best-effort; see the [Security Policy](docs/SECURITY.md).

> **The next release, 0.60, is being written anew.** Until it is out, the known defects of 0.59.x stay: read its
> [Known Issues](docs/KNOWN_ISSUES.md) before you use it, above all if browsers sign in to your API with a cookie, or
> if you use the Inspector. 0.60 changes the API and does not read the journal of 0.59, and no compatibility between minor releases is
> promised before 1.0. It is written in the open on the
> [`next`](https://github.com/ranvier-rs/ranvier/tree/next) branch; nothing there can be used yet.

**Current workspace: v0.59.0 release** — latest published: v0.59.0, 9 crates on [crates.io](https://crates.io/crates/ranvier)

- **v0.59**: a route says what it takes and answers (`RouteSpec`), and requests are decoded with those same types; `ranvier-openapi` is rebuilt on them and writes OpenAPI 3.1, the source of the TypeScript and Zod types of a frontend ([how](extensions/openapi/README.md)). `*_json_out` needs `JsonSchema` on its output ([migration](docs/MIGRATION.md)).
- **v0.58**: `ranvier-test`, `ranvier-compliance`, `llm`, `cluster`, `distributed` and singleton execution are gone ([replacements](docs/MIGRATION.md)); an execution shares the description of its workflow instead of copying it (`Axon::schematic` is an `Arc`); routes are matched without allocating. Its notice that 0.59 removes `ranvier-openapi` is withdrawn: the crate stays and is rebuilt.
- **v0.57**: a continued trace no longer repeats recorded steps behind a compensated step, a `branch` marker or a `parallel` section, and a later fault undoes the steps of earlier runs too; fewer writes per recorded execution (a one-step workflow takes two commits instead of five; `PersistenceStore::append_batch`); `HEAD` and `405` with `Allow` in `ranvier-http`; path values before decoding; an execution with `parallel` and a trace store is recorded to its end.
- **v0.56**: `ranvier-http` takes tower layers and a fallback service; the Inspector runs on hyper and tower; an Axon with a store records its own executions; `Outcome::effect_unknown()`; cookie credentials. What tower does better is gone (see [What 0.56 removed](#what-056-removed)).

Older lines: [Earlier releases](#earlier-releases) below and the [CHANGELOG](docs/CHANGELOG.md).

---

## When Ranvier Is the Right Choice

| Scenario | Ranvier? | Why |
|----------|----------|-----|
| Multi-step payment saga with rollback | **Yes** | `then_compensated()` — LIFO compensation on failure |
| KYC/AML cascade screening | **Yes** | Sequential fail-fast filter pipeline with audit trail |
| AI agent pipeline (classify → tool → execute) | **Yes** | Typed state progression across stages |
| CI diff of execution paths before deploy | **Yes** | Schematic extraction — diff without running code |
| Backend whose core is such workflows | **Yes** | `Ranvier::http()` serves its other endpoints too |
| Simple CRUD REST API | **No** | A general web framework is simpler when no step needs to be recorded or undone |
| High-throughput proxy/gateway | **No** | Per-step recording is overhead a proxy does not need |

---

## What 0.56 removed

Announced in 0.55. The [CHANGELOG](docs/CHANGELOG.md) lists every item with its replacement, and the
[migration notes](docs/MIGRATION.md) show the common changes.

- **Guards** other than `AuthGuard` and `IdempotencyGuard`. `HttpIngress::layer` takes any tower layer, and
  `tower-http` covers CORS, compression, body limits, request ids, security headers and access logs.
- **Crates:** `ranvier-guard` is now `ranvier_http::guard`; `ranvier-std` is gone.
- **`ranvier-http` features:** HTTP/3, htmx, askama templates, static file and SPA serving, multipart,
  WebSocket sessions and pagination. `HttpIngress::fallback_service` takes a tower service such as
  `tower_http::services::ServeDir`.
- **Inspector development-time routes:** relay, breakpoints, `/debug/*`, quick view, live events, and route samples.
- **VS Code extension:** supports Ranvier up to 0.55.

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
cargo add ranvier@0.59.0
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
[Quickstart](https://ranvier.studio/docs/quickstart). An Axon is an ordinary
value: besides `Ranvier::http()`, any program can run it with `Axon::execute`.

After that stable path, the CLI can scaffold a new project from one of three
templates:

```bash
cargo install ranvier-cli
ranvier new my-app    --template minimal        # One route, one transition
ranvier new my-orders --template saga           # Saga compensation hooks
ranvier new my-svc    --template observability  # Structured tracing
```

---

## A workflow behind an HTTP route

Each step that has an effect names the step that undoes it:

<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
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
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
@@block@@
Ok(())
}
-->

```rust
use ranvier::prelude::*;

let orders = Axon::typed::<OrderRequest, String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(validate_order)
    .then_compensated(reserve_inventory, release_inventory)
    .then_compensated(charge_payment, refund_payment)
    .then(complete_order);

Ranvier::http()
    .bind("127.0.0.1:3000")
    .post_typed("/api/orders", orders)
    .run(())
    .await?;
```

---

## Philosophy

**Opinionated Core, Flexible Edges**

- **Opinionated Core**: Ranvier enforces Transition/Outcome/Bus/Schematic for internal architecture. This is what makes Ranvier, Ranvier.
- **Flexible Edges**: At boundaries, use any Rust tool — tower, sqlx, diesel, redis. Integrate with the ecosystem you already know.

Read the full philosophy: [PHILOSOPHY.md](docs/PHILOSOPHY.md)

---

## Workspace Structure (9 crates)

1. `core/` — protocol-agnostic contracts (Transition, Outcome, Bus, Schematic)
2. `runtime/` — Axon execution engine, saga compensation, persistence
3. `http/` — HTTP ingress on hyper, with tower layers and the two guards that feed the Bus
4. `macros/` — `#[transition]`, `#[streaming_transition]`
5. `kit/` — facade crate (re-exports all as `ranvier`)
6. `extensions/inspector/` — operations server: open workflows, diagnosis, actions, approvals
7. `extensions/audit/` — audit trail logging
8. `extensions/openapi/` — OpenAPI 3.1 document from the routes, the source of the frontend types
9. `extensions/observe/` — OTLP traces and metrics adapter (`ranvier::observe` with the `otlp` feature)

`examples/` holds the 12 maintained examples.

---

## Earlier releases

- **v0.55**: shared approval stores for operator actions (PostgreSQL, Redis); `chrono` replaced by `time`; dependency majors (`redis` 1.x, `validator` 0.21).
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

**MSRV**: Rust `1.93.0` or newer (Edition 2024)

---

**Links**

- Website: https://ranvier.studio
- Docs: https://ranvier.studio/docs
- Crates.io: https://crates.io/crates/ranvier
- Examples: https://ranvier.studio/docs/examples-interactive
- GitHub Release: https://github.com/ranvier-rs/ranvier/releases
