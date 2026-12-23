# Ranvier Examples

**Updated:** 2026-12-02
**Workspace:** v0.54.0 release — 13 crates, Hyper 1.0 native (no tower/tower-http)
**Purpose:** Keep examples aligned with the direction of the library (typed, journaled business workflows):
1. Axon execution is explicit.
2. Schematic is analysis data, not an executable graph.
3. Protocol concerns stay in adapter layers.

> **Security Notice:** These examples are for **educational purposes only**.
> Before deploying to production, review the [Security Guide](../SECURITY.md)
> and ensure all secrets are loaded from environment variables, not hardcoded.
> Authentication examples require: `JWT_SECRET=your-secret-here cargo run`

**Inventory:** 11 published examples + 1 experimental example = 12 workspace example packages. Reduced from 75 in the 0.53 example reduction (section 2).

---

## 1. Example Support Tiers

`.ranvier-examples-manifest.json` is the source of truth for workspace example
metadata. Each example entry has:

- `tier`: web publication grouping (`core`, `lab`, or `repo`);
- `supportTier`: maintenance commitment (`canonical`, `supported`, `lab`, or
  `archive`);
- `owner`: the maintainer area responsible for keeping the example aligned;
- `ciGate`: developer, release, scheduled-lab, or excluded cadence;
- `manualLink`: user-facing instructions required for maintained examples;
- `supportRationale`: why the example earns ongoing maintenance capacity.

| Support tier | Count | CI obligation | Documentation obligation |
|---|---:|---|---|
| Canonical | 3 | Default developer `cargo check`, `cargo test`, and Clippy without external runtime services | First-run guide path and expected output |
| Supported | 4 | Release gate; tests run when `runtimeRequirements` is empty | Owner, runtime requirements, manual link, and maintenance rationale |
| Lab | 4 | Scheduled/on-demand lab gate; no routine release promise | Explicit runtime requirements and caveats |
| Archive | 1 | Excluded from release gates | Historical/exploratory only |

Canonical examples:

1. `hello-world` — HTTP ingress baseline
2. `basic-schematic` — schematic export + runtime baseline
3. `outcome-variants-demo` — Outcome variants baseline

Supported examples: `order-processing-demo`, `persistence-production-demo`,
`testing-patterns`, `retry-dlq-demo`.

Lab examples: `saga-compensation`, `triage-branching`, `otel-ops-demo`,
`inspector-demo`.

Archive example: `experimental/persistence-recovery-demo` (crash recovery
following the persistence runbook; candidate for promotion).

The portfolio cap stays at five Canonical and twelve Supported examples. A new
maintained example must prove a gap, name an owner and gate, provide a manual
link, and define how it will be retired or replace an existing example.

Routine Cargo commands use workspace `default-members`: the product crates
plus the Canonical examples. The local release bundle, release tags, and
explicit pre-release dispatches run the Supported lane. A weekly or explicit
Lab lane checks the Lab packages; it does not claim that optional external
services were exercised. Archive entries cannot be selected by the gate
runner. Every executable lane enforces its time budget and records its owner,
duration, fail-fast/no-retry policy, selected packages, and command results as
a 30-day CI artifact.

Supported, lab, and archive assignments are intentionally machine-owned in
`.ranvier-examples-manifest.json`. The compatibility catalog at
`examples/catalog.json` keeps the legacy A/B/C/D tier field for CLI and VS Code
consumers, but also mirrors `support_tier` and `owner`. Use:

```bash
node scripts/list_manifest_examples.mjs --verify-portfolio --verify-workspace-members
node scripts/list_manifest_examples.mjs --support-tiers canonical,supported
node scripts/list_manifest_examples.mjs --support-tiers canonical,supported --runtime none
node scripts/tiered_example_gate.mjs --lane developer --phase check
node scripts/tiered_example_gate.mjs --lane release --phase all
node scripts/tiered_example_gate.mjs --lane lab --phase all
```

---

## 2. Removed in 0.53 (example reduction)

The 0.53 release reduces the examples to the paths the project maintains:
durable multi-step workflows, the way they run inside a web server, and the
OTLP operations layer (docs/00_roadmap/FOCUS_ROADMAP_2027.md in the docs
repository). 63 examples were removed, including every HTTP feature demo,
auth, guard, OpenAPI, ecosystem (Diesel, SeaORM, sqlx, Redis, NATS,
Meilisearch), GraphQL, gRPC, background jobs, distributed lock, LLM, the
reference applications (`reference-todo-api`, `reference-ecommerce-order`,
`reference-chat-server`, `reference-fullstack-admin`) and three
experimental examples.

They remain in the history: `git checkout 13e6cbc372a2108f032525cba8596f189cff96f2 -- examples/<name>`
restores one (the last commit that contained all of them is `13e6cbc372a2108f032525cba8596f189cff96f2`).

---

## 3. Removed in v0.21.0

The following examples were removed because the crates they depended on were
consolidated or removed (23 → 10 crate consolidation):

- ~~`auth-jwt-role-demo`~~ → **restored in v0.27** using `ranvier_core::iam` + `Axon::with_iam()`
- ~~`guard-demo`~~ → **restored in v0.27** using `ranvier_std` Guard nodes
- `observe-http-demo` → use `otel-concept` or `otel-ops-demo` with external OTEL crates
- `otel-demo` → replaced by `otel-concept`
- ~~`graphql-service-demo`~~ → **restored in v0.27** as `graphql-async-graphql-demo`
- ~~`grpc-service-demo`~~ → **restored in v0.27** as `grpc-tonic-demo`
- ~~`db-example`~~ → **covered by** `ecosystem-diesel-demo`, `ecosystem-seaorm-demo`, `db-sqlx-demo`
- ~~`cluster-demo`~~ → **restored in v0.27** as `distributed-lock-demo`
- `status-demo` → implement as Transition node
- ~~`job-scheduler-demo`~~ → **restored in v0.27** as `background-jobs-demo`
- `session-demo` → use `session-pattern` for Transition-based sessions

---

## 4. Alignment Notes

1. When docs and code diverge, prefer Canonical examples first.
2. Archive examples should not be used as public API or architecture references
   until promoted.
3. Promotion criteria:
   - Compiles on workspace baseline
   - Matches current Axon/Schematic boundary language
   - Includes a short run path and expected output
   - Fits inside the maintained cap or replaces/de-scopes an existing entry
