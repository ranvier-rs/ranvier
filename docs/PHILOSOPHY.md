# Ranvier Philosophy: Opinionated Core, Flexible Edges

**Version:** 0.54.0 release
**Updated:** 2026-04-30
**Applies to:** ranvier-core, ranvier-runtime, ranvier-http
**Category:** Architecture

---

## Introduction

Ranvier is a Rust framework for building event-driven systems with a clear design philosophy: **Opinionated Core, Flexible Edges**. This document explains what that means, why it matters, and how to apply this philosophy when building with Ranvier.

**TL;DR**: Ranvier enforces a specific paradigm (Transition/Outcome/Bus/Schematic) for its internal architecture but gives you complete freedom to integrate with other Rust ecosystem tools (Tower, actix, Axum, etc.) at the boundaries.

---

## 1. Core Paradigm

> *"The core is what makes Ranvier, Ranvier."*

Ranvier's identity is built on four foundational concepts:

### 1.1. Transition

**Definition**: A `Transition` is a pure, composable function that transforms one state into another, optionally failing with a typed error. It is the fundamental unit of computation in Ranvier.

**Key characteristics**:
- **Pure**: Given the same input, always produces the same output (modulo async I/O)
- **Typed**: Input, output, and error types are explicit
- **Composable**: Transitions can be chained with `.then()` and `.parallel()`
- **Testable**: Easy to unit test in isolation

**Why it matters**:
- **Type safety**: Compiler catches invalid state transitions at build time
- **Composition**: Build complex workflows by chaining simple transitions
- **Visibility**: Each transition appears as a node in the Schematic graph
- **Testing**: Mock inputs/outputs without touching infrastructure

**Example**:
<!-- docs-snippet
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { body: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ValidRequest { body: String }
impl From<Request> for ValidRequest {
    fn from(req: Request) -> Self { Self { body: req.body } }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { EmptyBody, Compute(String) }
async fn compute(input: &ValidRequest) -> Result<String, AppError> {
    Ok(input.body.clone())
}
fn _example() {
@@block@@
}
-->

```rust
use ranvier::prelude::*;

#[transition]
async fn validate_input(req: Request) -> Outcome<ValidRequest, AppError> {
    if req.body.is_empty() {
        return Outcome::fault(AppError::EmptyBody);
    }
    Outcome::next(ValidRequest::from(req))
}

#[transition]
async fn process(input: ValidRequest) -> Outcome<Response, AppError> {
    // Business logic here
    match compute(&input).await {
        Ok(result) => Outcome::next(Response::new(result)),
        Err(error) => Outcome::fault(error),
    }
}

// Compose:
let pipeline = Axon::typed::<Request, AppError>("request-pipeline")
    .then(validate_input)
    .then(process);
```

### 1.2. Outcome

**Definition**: An `Outcome` is Ranvier's result type that represents success (`ok`) or failure (`err`) with explicit error types. It is similar to `Result<T, E>` but integrates with the Transition system.

**Key characteristics**:
- **Explicit errors**: Each transition declares its error type
- **Bus integration**: Successful outcomes can store values in the Bus
- **Schematic metadata**: Outcomes carry metadata for visualization
- **Ergonomic**: `?` operator works, plus helper methods like `.map()`, `.and_then()`

**Why it matters**:
- **Error transparency**: See all possible failures in the type signature
- **Graceful degradation**: Handle errors at the right level (transition, pipeline, global)
- **Debugging**: Outcome metadata helps trace failures through the schematic

**Example**:
<!-- docs-snippet
use ranvier::prelude::*;
struct UserId(u64);
struct User { name: String }
struct Profile;
struct EnrichedUser { user: User, profile: Profile }
#[derive(Debug)]
struct DbError;
#[derive(Debug)]
struct AppError;
impl From<DbError> for AppError {
    fn from(_: DbError) -> Self { AppError }
}
struct Database;
impl Database {
    async fn get_user(&self, id: UserId) -> Result<User, DbError> { todo!(); }
    async fn fetch_profile(&self, user: &User) -> Result<Profile, DbError> { todo!(); }
}
-->

```rust
// Transition returns Outcome
#[transition]
async fn fetch_user(id: UserId, db: &Database) -> Outcome<User, AppError> {
    match db.get_user(id).await {
        Ok(user) => Outcome::next(user),
        Err(e) => Outcome::fault(AppError::from(e)),
    }
}

// The previous step's Next value becomes this step's input
#[transition]
async fn enrich_user(user: User, db: &Database) -> Outcome<EnrichedUser, AppError> {
    let profile = match db.fetch_profile(&user).await {
        Ok(profile) => profile,
        Err(e) => return Outcome::fault(AppError::from(e)),
    };
    Outcome::next(EnrichedUser { user, profile })
}
```

### 1.3. Bus

**Definition**: The `Bus` is a type-safe, in-memory store for sharing state between transitions within a single execution context. Think of it as dependency injection for data.

**Key characteristics**:
- **Type-indexed**: Store and retrieve values by their type (like `TypeMap`)
- **Automatic injection**: Transitions can request values from the Bus via parameters
- **Scoped**: Each execution has its own Bus instance (no global state)
- **Immutable references**: Transitions receive `&T` from the Bus (no ownership transfer)

**Why it matters**:
- **Explicit dependencies**: Transition signatures show what data they need
- **No magic globals**: All state is explicit and scoped to the execution
- **Testability**: Inject mock values into the Bus for testing
- **Context propagation**: Pass authentication, tenant ID, etc. through the pipeline

**Example**:
<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { MissingToken, InvalidToken, Unauthorized }
fn extract_token(req: &Request) -> Option<&str> { req.authorization.as_deref() }
async fn validate(token: &str) -> Result<AuthContext, AuthError> { todo!(); }
-->

```rust
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    let Some(token) = extract_token(&req) else {
        return Outcome::fault(AuthError::MissingToken);
    };
    let auth = match validate(token).await {
        Ok(auth) => auth,
        Err(e) => return Outcome::fault(e),
    };
    // Store AuthContext in the Bus for downstream transitions
    bus.insert(auth);
    Outcome::next(req)
}

#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Read AuthContext from the Bus (by type)
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Unauthorized),
    }
}

#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> {
    // AuthContext from the Bus, the request as the input
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(AuthError::Unauthorized);
    };
    Outcome::next(Response::new(format!("Hello, {}", auth.subject)))
}
```

### 1.4. Schematic

**Definition**: A `Schematic` is a directed acyclic graph (DAG) representation of your transition pipeline. It serves as both a runtime execution model and a visual artifact (JSON) that tools like VSCode can render.

**Key characteristics**:
- **Nodes**: Each transition is a node
- **Edges**: Data flow between transitions
- **Metadata**: Types, error paths, execution stats
- **Serializable**: Export to `schematic.json` for visualization

**Why it matters**:
- **Visibility**: See your entire data flow at a glance (in VSCode Circuit view)
- **Documentation**: The schematic IS the documentation (always up-to-date)
- **Debugging**: Trace errors through the graph, see which node failed
- **Optimization**: Identify bottlenecks, parallelize where possible

**Example**:
<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { MissingToken, InvalidToken, Unauthorized }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn handle_request(req: Request, bus: &mut Bus) -> Outcome<Response, AuthError> { todo!(); }
async fn _example(request: Request) -> Result<(), Box<dyn std::error::Error>> {
@@block@@
Ok(())
}
-->

```rust
// Build a circuit
let pipeline = Axon::typed::<Request, AuthError>("admin-request")
    .then(authenticate)
    .then(authorize)
    .then(handle_request);

// Execute
let mut bus = Bus::new();
let report = pipeline.execute(request, &(), &mut bus).await;

// Export the Schematic to JSON (for VSCode visualization)
let json = serde_json::to_string_pretty(pipeline.schematic())?;
std::fs::write("schematic.json", json)?;
```

**Visualization** (in VSCode):
```mermaid
graph LR
    A["authenticate\nOutput: AuthContext"] --> B["authorize\nInput: &AuthCtx"]
    B --> C["handle_request\nInput: &AuthCtx, &Req"]
```

---

## 2. Why Opinionated Core?

> *"Constraints enable clarity."*

Ranvier's core is deliberately opinionated for three strategic reasons. While "opinionated" might sound limiting, it is what makes Ranvier productive and distinct.

### 2.1. Identity: What Makes Ranvier, Ranvier?

**Problem**: Rust has many web frameworks (Actix, Axum, Rocket, Warp, Tide...). Why another one?

**Answer**: Ranvier is not "another web framework" — it's a **schematic-first, event-driven framework**. The Transition/Outcome/Bus/Schematic paradigm is our unique value proposition.

If we made Transition optional or Bus configurable, we would lose our identity and become yet another HTTP wrapper around Hyper.

**Concrete benefits**:
- **Unique niche**: Ranvier excels at complex, stateful workflows (multi-step auth, saga patterns, event sourcing)
- **Visual debugging**: No other Rust framework gives you VSCode-integrated circuit views
- **Type-driven composition**: The compiler guides you toward correct architectures

**Analogy**:
- **Actix** = "actor model for web apps"
- **Axum** = "ergonomic routing with Tower middleware"
- **Ranvier** = "schematic-first, visualizable data flows"

Each has a clear identity. Ranvier's opinionated core IS that identity.

### 2.2. Learning Curve: One Right Way, Not Ten Ways

**Problem**: Flexible frameworks offer choice, but choice creates cognitive load. Should I use middleware X or Y? Pattern A or B?

**Ranvier's approach**:
- **One blessed path**: Use Transition for business logic. Always.
- **Clear migration**: If you need ecosystem tools, there's a documented integration path
- **Reduced decision fatigue**: New users don't waste time evaluating alternatives

**Example**:
<!-- docs-snippet
use ranvier::prelude::*;
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
-->

```rust
// ❌ Confusion in a flexible framework:
// "Do I use middleware? Extractors? Guards? Service layers?"

// ✅ Clarity in Ranvier:
// "Write a Transition. Chain with .then(). Done."
#[transition]
async fn my_logic(input: Input) -> Outcome<Output, Error> {
    // Business logic here
    let output = Output::from(input);
    Outcome::next(output)
}
```

**Learning ROI**:
- **Week 1**: Learn Transition/Outcome/Bus → productive immediately
- **Week 2**: Learn Schematic visualization → debugging superpowers
- **Week 3**: Learn ecosystem integration (if needed) → best of both worlds

Compare this to frameworks where weeks 1-3 are spent asking "which crate should I use for X?"

### 2.3. Consistency: Codebases That Look Alike

**Problem**: In flexible frameworks, every team and project invents its own patterns. Onboarding new developers is slow because every codebase is unique.

**Ranvier's approach**: All Ranvier codebases follow the same structure:
```
src/
├── transitions/   # Business logic (Transition functions)
├── outcomes/      # Domain types
├── schematics/    # Pipeline composition
└── main.rs        # Axon setup
```

**Benefits**:
- **Faster onboarding**: Developers moving between Ranvier projects recognize the patterns instantly
- **Easier code review**: Reviewers know what "good Ranvier code" looks like
- **Tool support**: Editors, linters, generators can assume a consistent structure

**Analogy**: Rails' "convention over configuration" made Ruby teams highly productive. Ranvier applies the same principle to Rust event-driven systems.

**Real-world impact**:
- Team A's authentication flow looks like Team B's payment flow → transfer knowledge easily
- Ranvier examples from GitHub work in your project with minimal changes
- VSCode extensions can provide smart completions (they know the structure)

---

## 3. Why Flexible Edges?

> *"Integrate, don't isolate."*

While the core is opinionated, Ranvier embraces the Rust ecosystem at its boundaries. "Flexible Edges" means you can use any Rust library, framework, or pattern at the integration points.

### 3.1. Ecosystem Integration: Standing on the Shoulders of Giants

**Problem**: If Ranvier enforced its paradigm everywhere, you would need Ranvier-specific versions of every tool:
- Ranvier-HTTP, Ranvier-DB, Ranvier-Cache, Ranvier-Metrics, Ranvier-Tracing...
- This approach is unsustainable and isolates Ranvier from the broader Rust community.

**Solution**: Ranvier's core (Transition/Bus/Schematic) is protocol-agnostic. At the edges, use whatever you want:
- **HTTP**: Hyper 1.0, Tower, actix-web, Axum, warp
- **Database**: sqlx, diesel, sea-orm, mongodb
- **Caching**: redis, memcached, in-memory
- **Metrics**: Prometheus, OpenTelemetry, statsd
- **Tracing**: tracing, log, slog
- **Static assets**: nginx, Caddy, object storage/CDN, or `Ranvier::http().serve_dir()` when one process should serve both API and a built frontend

**Example**: Using Tower middleware with Ranvier
<!-- docs-snippet
struct Request;
struct Response;
impl From<Request> for Response {
    fn from(_: Request) -> Self { Response }
}
#[derive(Debug)]
struct AppError;
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, timeout::TimeoutLayer, trace::TraceLayer};
use ranvier::prelude::*;

// Tower handles infrastructure (CORS, tracing, timeouts)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .service(ranvier_handler);

// Ranvier handles business logic (inside ranvier_handler)
#[transition]
async fn business_logic(req: Request) -> Outcome<Response, AppError> {
    // Pure business logic, no infrastructure concerns
    Outcome::next(Response::from(req))
}
```

**Benefits**:
- **Reuse existing knowledge**: If your team knows Tower, use Tower layers
- **Leverage battle-tested code**: Tower's CORS/Trace/Timeout are production-hardened
- **Stay current**: When tower-http releases v0.7, you can upgrade immediately (no "waiting for Ranvier support")

Static asset delivery follows the same rule. Ranvier can co-serve a built SPA or
admin UI at the ingress boundary, but pure static hosting and CDN-style asset
delivery remain edge concerns better handled by dedicated servers or platforms.

### 3.2. Gradual Migration: From X to Ranvier, Step by Step

**Problem**: "All or nothing" frameworks are risky. Rewriting a production application from scratch is expensive and dangerous.

**Solution**: Ranvier allows incremental adoption:

**Migration Path 1: Tower → Ranvier**
1. **Week 1**: Keep existing Tower layers, replace one handler with Ranvier Transition
2. **Week 2**: Replace more handlers, keep Tower infrastructure
3. **Week 3**: Start converting Tower middleware to Transitions (if desired)
4. **Result**: Production-proven incremental migration, rollback if needed

**Migration Path 2: Ranvier + existing tools**
- Start new feature in Ranvier (for visualization benefits)
- Keep legacy code as-is (interoperate via HTTP/gRPC)
- No "big rewrite", just gradual improvement

**Example**: Hybrid approach
<!-- docs-snippet
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug)]
enum Error { Unauthenticated }
fn legacy_auth_check(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_pipeline;
fn _example() {
@@block@@
}
-->

```rust
// Legacy Tower auth layer (keep it, it works)
let auth_layer = ValidateRequestHeaderLayer::custom(legacy_auth_check);

// New Ranvier business logic (get visualization)
#[transition]
async fn new_feature(_input: (), bus: &mut Bus) -> Outcome<Response, Error> {
    // Modern code with Schematic visualization
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(Error::Unauthenticated);
    };
    Outcome::next(Response::new(format!("Hello, {}", auth.subject)))
}

// Combine (ranvier_pipeline: your Tower service that runs a Ranvier Axon,
// your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(auth_layer)  // Tower (legacy)
    .service(ranvier_pipeline);  // Ranvier (new)
```

**Real-world scenario**:
- **Company X** has 50 Tower-based services
- Adopts Ranvier for new "payment orchestration" service (needs complex workflows)
- Payment service uses Ranvier Transitions, but still calls existing Tower services
- **Result**: Best of both worlds, no disruption

### 3.3. User Autonomy: You Know Your Constraints Best

**Problem**: Framework authors cannot predict every use case. Rigid frameworks force workarounds when your needs diverge from the expected path.

**Ranvier's philosophy**: We're opinionated about **what** (use Transitions for business logic), not **how** (you choose HTTP server, DB, deployment).

**Autonomy examples**:

**Example 1: HTTP Server**
- Ranvier doesn't dictate Hyper vs actix-web vs Axum
- Use `ranvier-http` (Hyper-based) for simplicity
- Or integrate Ranvier into your existing Axum app:
  <!-- docs-snippet
  use ranvier::prelude::*;
  use axum::extract::State;
  use std::sync::Arc;
  -->

  ```rust
  // Axum route that calls Ranvier
  async fn axum_handler(
      State(pipeline): State<Arc<Axon<String, String, String>>>,
      body: String,
  ) -> String {
      let mut bus = Bus::new();
      match pipeline.execute(body, &(), &mut bus).await {
          ExecutionReport::Unpersisted { result: Outcome::Next(reply), .. } => reply,
          _ => "pipeline did not complete".to_string(),
      }
  }
  ```

**Example 2: Database**
- Ranvier doesn't force sqlx vs diesel
- Write a Transition that uses *your* DB library:
  <!-- docs-snippet
  use ranvier::prelude::*;
  use sqlx::PgPool;
  #[derive(sqlx::FromRow)]
  struct User { id: i64, name: String }
  struct UserId(i64);
  -->

  ```rust
  #[transition]
  async fn fetch_user(id: UserId, pool: &PgPool) -> Outcome<User, String> {
      // Use sqlx, diesel, sea-orm, whatever you want
      let user = try_outcome!(sqlx::query_as("SELECT ...").fetch_one(pool).await);
      Outcome::next(user)
  }
  ```

**Example 3: Deployment**
- Ranvier doesn't mandate Docker/K8s/serverless
- Deploy as a binary, container, Lambda — Ranvier is just Rust code

**Trade-off transparency**:
Ranvier tells you:
- ✅ "Use Transition for business logic" (opinionated)
- ✅ "Integrate Tower if you need CORS" (flexible)
- ❌ "You must use our HTTP crate" (too opinionated)
- ❌ "Figure out everything yourself" (too flexible)

**Sweet spot**: Opinionated where it matters (paradigm), flexible where it doesn't (infrastructure).

---

## 4. Boundary: Where Core Ends, Edges Begin

> *"Know where to be rigid, know where to be flexible."*

Understanding the boundary between "core" (opinionated) and "edges" (flexible) is crucial for effective Ranvier usage. Here is a clear map:

### 4.1. Core Territory (Opinionated — Must Use Ranvier Paradigm)

These must use Transition/Outcome/Bus/Schematic:

| Domain | Rule | Why |
|--------|------|-----|
| **Business logic** | Use `#[transition]` | Visualization, composition, testability |
| **Data flow** | Return `Outcome<T, E>` | Type-safe error propagation |
| **State sharing** | Store in `Bus` | Explicit dependencies |
| **Pipeline composition** | Use `Axon::then()`, `.parallel()` | Schematic graph generation |
| **Domain errors** | Define custom error enums | Clear failure modes |

**Examples of Core patterns**:

<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order { items: Vec<String> }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ValidOrder { items: Vec<String> }
impl From<Order> for ValidOrder {
    fn from(order: Order) -> Self { Self { items: order.items } }
}
#[derive(Clone)]
struct TaxRate(f64);
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct TaxedOrder { items: Vec<String>, tax_rate: f64 }
impl TaxedOrder {
    fn new(order: ValidOrder, rate: TaxRate) -> Self { Self { items: order.items, tax_rate: rate.0 } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum OrderError { EmptyOrder, MissingTaxRate }
#[transition]
async fn apply_discount(order: TaxedOrder) -> Outcome<TaxedOrder, OrderError> { todo!(); }
fn _example() {
@@block@@
}
-->

```rust
// ✅ Core: Business logic as Transition
#[transition]
async fn validate_order(order: Order) -> Outcome<ValidOrder, OrderError> {
    if order.items.is_empty() {
        return Outcome::fault(OrderError::EmptyOrder);
    }
    Outcome::next(ValidOrder::from(order))
}

// ✅ Core: State in Bus
#[transition]
async fn calculate_tax(order: ValidOrder, bus: &mut Bus) -> Outcome<TaxedOrder, OrderError> {
    // tax_rate read from the Bus
    let Ok(tax_rate) = bus.get_cloned::<TaxRate>() else {
        return Outcome::fault(OrderError::MissingTaxRate);
    };
    Outcome::next(TaxedOrder::new(order, tax_rate))
}

// ✅ Core: Composition with Axon
let pipeline = Axon::typed::<Order, OrderError>("order")
    .then(validate_order)
    .then(calculate_tax)
    .then(apply_discount);
```

**Anti-patterns** (using external patterns in core):
<!-- docs-snippet
use std::sync::Mutex;
use ranvier::prelude::AuthContext;
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
-->

```rust
// ❌ Don't: Regular function instead of Transition
async fn my_logic(input: Input) -> Result<Output, Error> {
    // Won't appear in Schematic, can't compose with .then()
    Ok(Output::from(input))
}

// ❌ Don't: Global state instead of Bus
static AUTH: Mutex<Option<AuthContext>> = Mutex::new(None);
// Implicit dependencies, not testable, not visualized
```

### 4.2. Edge Territory (Flexible — Use Any Rust Tool)

These can use any Rust library or pattern:

| Domain | Flexibility | Examples |
|--------|-------------|----------|
| **HTTP server** | Any | Hyper, Tower, Axum, actix-web, warp |
| **Database** | Any | sqlx, diesel, sea-orm, mongodb, postgres |
| **Caching** | Any | redis, memcached, moka, dashmap |
| **Serialization** | Any | serde_json, bincode, msgpack, protobuf |
| **Metrics** | Any | prometheus, opentelemetry, statsd |
| **Tracing** | Any | tracing, log, slog, env_logger |
| **Async runtime** | Any | tokio, async-std, smol (Ranvier is runtime-agnostic) |
| **Static asset delivery** | Any | nginx, Caddy, object storage/CDN, `serve_dir()`, `spa_fallback()` |

Static asset serving is an edge convenience. Use Ranvier when the assets are
attached to your application boundary; use dedicated servers or CDNs when asset
delivery itself is the primary workload.

**Examples of Edge integrations**:

<!-- docs-snippet
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)]
struct User { id: i64, name: String }
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
// ✅ Edge: Tower middleware
use tower::ServiceBuilder;
use tower_http::cors::CorsLayer;

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .service(ranvier_handler);

// ✅ Edge: sqlx for database
#[transition]
async fn fetch_user(id: i64, pool: &PgPool) -> Outcome<User, String> {
    let user = try_outcome!(
        sqlx::query_as("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
    );
    Outcome::next(user)
}

// ✅ Edge: redis for caching
use redis::AsyncCommands;

#[transition]
async fn get_cached(key: String, cache: &redis::Client) -> Outcome<String, String> {
    let mut conn = try_outcome!(cache.get_multiplexed_async_connection().await);
    let value: String = try_outcome!(conn.get(&key).await);
    Outcome::next(value)
}
```

### 4.3. Gray Zones (Context-Dependent)

Some domains can go either way. Choose based on your needs:

#### Gray Zone 1: Middleware / Guards

**Question**: Should I use Tower middleware or Ranvier Transition for authentication?

**Answer**: Both are valid. Choose based on trade-offs:

| Approach | Pro | Con | When to use |
|----------|-----|-----|-------------|
| **Transition-based** | Schematic visualization, testable, composable | Ranvier-specific | New projects, need visualization |
| **Tower middleware** | Ecosystem reuse, team knowledge | Not in Schematic | Existing Tower app, team knows Tower |

<!-- docs-snippet
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
struct Request;
#[derive(Debug)]
enum AuthError { Unauthorized }
fn verify_bearer(req: &Request) -> Option<AuthContext> { todo!(); }
fn check_authorization(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
// Option A: Transition (Ranvier way, visualized)
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Appears in Schematic graph
    let Some(auth) = verify_bearer(&req) else {
        return Outcome::fault(AuthError::Unauthorized);
    };
    bus.insert(auth);
    Outcome::next(req)
}

// Option B: Tower (ecosystem way, not visualized)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(ValidateRequestHeaderLayer::custom(check_authorization))
    .service(ranvier_handler);
```

#### Gray Zone 2: Error Handling

**Question**: Should I use `Outcome<T, E>` or `Result<T, E>`?

**Answer**:
- **Inside Transitions**: Always `Outcome` (required by #[transition])
- **Outside Transitions** (helpers, utils): `Result` is fine, convert at boundary

<!-- docs-snippet
use ranvier::prelude::*;
use std::path::{Path, PathBuf};
struct Config { text: String }
#[derive(Debug)]
struct LoadError(std::io::Error);
impl From<std::io::Error> for LoadError {
    fn from(error: std::io::Error) -> Self { LoadError(error) }
}
#[derive(Debug)]
struct AppError(LoadError);
impl From<LoadError> for AppError {
    fn from(error: LoadError) -> Self { AppError(error) }
}
-->

```rust
// Helper function (outside Transition) — Result OK
fn parse_config(path: &Path) -> Result<Config, LoadError> {
    let text = std::fs::read_to_string(path)?;
    Ok(Config { text })
}

// Transition (core) — Outcome required
#[transition]
async fn load_config(path: PathBuf) -> Outcome<Config, AppError> {
    // Convert Result → Outcome at the boundary
    match parse_config(&path) {
        Ok(config) => Outcome::next(config),
        Err(e) => Outcome::fault(AppError::from(e)),
    }
}
```

#### Gray Zone 3: State Management

**Question**: Should I use Bus or framework-specific state (e.g., Axum `State`)?

**Answer**:
- **Request-scoped data** (auth, tenant): Bus (visualized in Schematic)
- **Global shared resources** (DB pool, config): Framework state or Arc

<!-- docs-snippet
use ranvier::prelude::*;
use axum::extract::State;
use std::sync::Arc;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Unauthorized }
#[derive(Clone)]
struct AppState { pool: sqlx::PgPool, pipeline: Arc<Axon<Request, Response, AppError>> }
-->

```rust
// Request-scoped: Bus (changes per request)
#[transition]
async fn handler(req: Request, bus: &mut Bus) -> Outcome<Response, AppError> {
    // auth, tenant from Bus
    let (Ok(auth), Ok(tenant)) = (bus.get_cloned::<AuthContext>(), bus.get_cloned::<TenantId>()) else {
        return Outcome::fault(AppError::Unauthorized);
    };
    Outcome::next(Response::new(format!("{} @ {}", auth.subject, tenant.as_str())))
}

// Global shared: Axum State (same for all requests)
async fn axum_route(State(state): State<AppState>) -> String {
    // pool, pipeline shared across requests
    let AppState { pool, pipeline } = state;
    format!("pool size: {}", pool.size())
}
```

**Rule of thumb**:
- **Core** (business logic, data flow, composition) → Ranvier paradigm
- **Edges** (infrastructure, I/O, deployment) → Any Rust tool
- **Gray zones** → Choose based on: visualization needs, team knowledge, migration path

---

## 5. Decision Framework

> *"How to choose your approach."*

When you face a choice between "Ranvier way" and "ecosystem way", use this framework:

### 5.1. Questions to Ask

Ask these questions in order. The first "Yes" determines your approach:

| # | Question | If Yes | Why |
|---|----------|--------|-----|
| **1** | **Is this core business logic?**<br/>(validation, calculation, orchestration) | Ranvier way | Visualization, composition, testability |
| **2** | **Do I need to see it in the Schematic graph?**<br/>(debug complex flows, document for team) | Ranvier way | Only Transitions appear in Circuit view |
| **3** | **Is this pure infrastructure?**<br/>(CORS, TLS, rate limiting, circuit breaking) | Ecosystem way | Reuse battle-tested libraries (Tower) |
| **4** | **Am I migrating from an existing codebase?**<br/>(Tower app, actix service) | Hybrid | Start with ecosystem, gradually adopt Ranvier |
| **5** | **Does my team already know tool X?**<br/>(Tower, Axum, diesel) | Ecosystem way → Ranvier | Use existing knowledge, wrap in Transition later |
| **6** | **Is this a one-off utility?**<br/>(config parser, CLI arg handler) | `Result<T,E>` | Don't force Transition on non-pipeline code |

### 5.2. Example Scenarios

#### Scenario 1: Authentication

**Context**: You need to verify JWT tokens before handling requests.

**Decision tree**:
1. **Is this core business logic?** → Partially (authorization is, JWT parsing isn't)
2. **Do I need visualization?** → If complex (multi-factor, role-based), Yes
3. **Existing Tower app?** → If yes, start with Tower

**Recommendation**:

| Situation | Approach | Why |
|-----------|----------|-----|
| **New project** | Transition-based | Visualize auth flow, test easily |
| **Existing Tower app** | Tower middleware | Don't break working code |
| **Complex RBAC** | Transition-based | Need to see `authenticate → check_subscription → authorize` in Schematic |
| **Simple API key** | Tower middleware | Overkill to use Transition for 1 line |

**Code**:
<!-- docs-snippet
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Response;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { InvalidToken, NoSubscription, Forbidden }
fn verify_token(req: &Request) -> Option<AuthContext> { todo!(); }
#[transition]
async fn handle_request(req: Request) -> Outcome<Response, AuthError> { todo!(); }
fn require_secret_token(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
// Simple case: Tower middleware (not visualized)
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(ValidateRequestHeaderLayer::custom(require_secret_token))
    .service(ranvier_handler);

// Complex case: Transitions (visualized), sharing AuthContext through the Bus
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    let Some(auth) = verify_token(&req) else {
        return Outcome::fault(AuthError::InvalidToken);
    };
    bus.insert(auth);
    Outcome::next(req)
}

#[transition]
async fn check_subscription(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("subscriber") => Outcome::next(req),
        _ => Outcome::fault(AuthError::NoSubscription),
    }
}

#[transition]
async fn authorize(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.has_role("admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Forbidden),
    }
}

let pipeline = Axon::typed::<Request, AuthError>("protected")
    .then(authenticate)
    .then(check_subscription)
    .then(authorize)
    .then(handle_request);
```

#### Scenario 2: CORS

**Context**: Need to add CORS headers to HTTP responses.

**Decision tree**:
1. **Is this core business logic?** → No (pure infrastructure)
2. **Do I need visualization?** → No (static config)
3. **Existing solution?** → Yes (`tower-http::cors`)

**Recommendation**: ✅ **Use Tower's `CorsLayer`** (ecosystem way)

**Code**:
<!-- docs-snippet
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
use tower::ServiceBuilder;
use tower_http::cors::{CorsLayer, Any};

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
    )
    .service(ranvier_handler);
```

**Why not Transition?**
- CORS is static configuration (not dynamic logic)
- Tower's `CorsLayer` is battle-tested
- No benefit from visualization (no branching logic)

#### Scenario 3: Database Access

**Context**: Fetch/insert data from PostgreSQL.

**Decision tree**:
1. **Is this core business logic?** → Partially (queries are infrastructure, *what* to fetch is logic)
2. **Do I need visualization?** → Depends on complexity

**Recommendation**: **Transition wrapping your DB library of choice**

| DB Library | Use in Transition | Why |
|------------|-------------------|-----|
| **sqlx** | ✅ | Async-native, type-checked SQL |
| **diesel** | ✅ | Type-safe query builder |
| **sea-orm** | ✅ | Active Record pattern |

**Code**:
<!-- docs-snippet
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)]
struct User { id: i64, name: String }
#[derive(Clone)]
struct Amount(i64);
-->

```rust
// Use any DB library inside a Transition
#[transition]
async fn fetch_user(id: i64, pool: &PgPool) -> Outcome<User, String> {
    let user = try_outcome!(
        sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
            .bind(id)
            .fetch_one(pool)
            .await
    );
    Outcome::next(user)
}

#[transition]
async fn update_balance(user: User, pool: &PgPool, bus: &mut Bus) -> Outcome<User, String> {
    // Appears in Schematic: fetch_user → update_balance
    let amount = bus.get_cloned::<Amount>().map(|a| a.0).unwrap_or(0);
    try_outcome!(
        sqlx::query("UPDATE users SET balance = balance + $1 WHERE id = $2")
            .bind(amount)
            .bind(user.id)
            .execute(pool)
            .await
    );
    Outcome::next(user)
}
```

**Why Transition?**
- Visualize query sequence in Schematic
- Test with mock DB pool
- Compose with other Transitions (e.g., `fetch → validate → update → audit`)

#### Scenario 4: Metrics/Tracing

**Context**: Add Prometheus metrics or OpenTelemetry traces.

**Decision tree**:
1. **Is this core business logic?** → No (observability is infrastructure)
2. **Existing solution?** → Yes (Tower's `TraceLayer`, prometheus crate)

**Recommendation**: ✅ **Use Tower/ecosystem tools**

**Code**:
<!-- docs-snippet
use ranvier::prelude::*;
use tower::ServiceBuilder;
#[derive(Debug)]
struct Input;
struct Output;
impl From<Input> for Output {
    fn from(_: Input) -> Self { Output }
}
#[derive(Debug)]
struct Error;
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
use tower_http::trace::TraceLayer;

// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
let app = ServiceBuilder::new()
    .layer(TraceLayer::new_for_http())  // Automatic tracing
    .service(ranvier_handler);

// Or manual instrumentation inside Transition:
#[transition]
async fn process(input: Input) -> Outcome<Output, Error> {
    tracing::info!("Processing input: {:?}", input);
    // ...
    Outcome::next(Output::from(input))
}
```

#### Scenario 5: WebSocket Handling

**Context**: Need bidirectional real-time communication.

**Decision tree**:
1. **Is this core business logic?** → Partially (message handling is)
2. **Do I need visualization?** → If complex state machine, Yes

**Recommendation**: **Hybrid** — Tower for WebSocket upgrade, Transition for message processing

**Code**:
<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ChatMessage { text: String }
fn _example(message_pipeline: Axon<ChatMessage, ChatMessage, String>) {
@@block@@
}
-->

```rust
// The HTTP ingress upgrades HTTP → WebSocket
let ingress = Ranvier::http::<()>().ws("/ws", move |mut socket, _resources, _bus| {
    let message_pipeline = message_pipeline.clone();
    async move {
        // Inside WebSocket handler:
        while let Ok(Some(msg)) = socket.next_json::<ChatMessage>().await {
            // Ranvier Transition processes each message
            let mut bus = Bus::new();
            let report = message_pipeline.execute(msg, &(), &mut bus).await;
            if let ExecutionReport::Unpersisted { result: Outcome::Next(reply), .. } = report {
                if socket.send_json(&reply).await.is_err() {
                    break;
                }
            }
        }
    }
});
```

### 5.3. Decision Flowchart

```mermaid
graph TD
    START([START]) --> Q1{Core business logic?}
    Q1 -->|Yes| R1["Ranvier way (Transition)"]
    Q1 -->|No| Q2{Need visualization?}
    Q2 -->|Yes| R2[Ranvier way]
    Q2 -->|No| Q3{Pure infrastructure?}
    Q3 -->|Yes| E1["Ecosystem way (Tower/library)"]
    Q3 -->|No| Q4{Migrating existing?}
    Q4 -->|Yes| H1["Hybrid (Tower + Ranvier)"]
    Q4 -->|No| D1["Ranvier way (when in doubt)"]
```

### 5.4. Summary Table

| Domain | Ranvier Way | Ecosystem Way | Hybrid |
|--------|-------------|---------------|--------|
| **Business logic** | ✅ Always | ❌ Never | - |
| **Complex auth** | ✅ Recommended | ⚠️ Possible | ✅ Common |
| **CORS** | ❌ Overkill | ✅ Use Tower | - |
| **Database** | ✅ Wrap in Transition | ⚠️ Direct use OK | ✅ Common |
| **Metrics** | ⚠️ Manual | ✅ Use Tower | - |
| **Middleware** | ✅ For business rules | ✅ For infrastructure | ✅ Common |
| **WebSocket** | ✅ Message processing | ✅ Upgrade logic | ✅ Recommended |

**Key**: ✅ Recommended | ⚠️ Acceptable | ❌ Anti-pattern

---

## 6. Decision Tree

> *"What should I use for my project?"*

This decision tree helps you choose the right approach for your specific situation. Follow the flowchart, then see detailed recommendations below.

### 6.1. Quick Decision Flowchart

```mermaid
graph TD
    START["Should I use Ranvier, Tower, or both?"] --> Q1{"Q1: Are you starting a<br/>NEW project from scratch?"}
    Q1 -->|YES| RW["Ranvier Way (Transition)<br/>✅ Recommended:<br/>- Full visibility<br/>- Clean slate<br/>- Best practices"]
    Q1 -->|NO| Q2{"Q2: Existing codebase?"}
    Q2 -->|YES| Q3{Tower app?}
    Q2 -->|NO| Q4{Other framework?}
    Q3 -->|YES| HY["Hybrid (Tower + Ranvier)<br/>✅ Start:<br/>- Keep Tower layers<br/>- Add Ranvier for new features"]
    Q3 -->|NO| Q5{actix/Axum?}
    Q5 -->|YES| EM[Embed in actix]
    Q5 -->|NO| CW[Custom wrap]
    Q4 --> ST[Standalone service?]
    ST --> RE["Ranvier with<br/>ecosystem tools"]
```

### 6.2. Detailed Decision Paths

#### Path 1: New Project ✅ (Recommended)

**Situation**: Starting from scratch, no existing codebase.

**Recommendation**: **Pure Ranvier (Transition-based)**

**Why**:
- ✅ No legacy constraints
- ✅ Full Schematic visualization from day 1
- ✅ Team learns one paradigm (not mixing patterns)
- ✅ Clean, testable architecture

**How to start**:
```bash
# Create new project
cargo new my-app
cd my-app

# Add Ranvier
cargo add ranvier --features http

# Write first transition
cat > src/main.rs <<'EOF'
use ranvier::prelude::*;

#[transition]
async fn hello() -> Outcome<String, Never> {
    Outcome::ok("Hello from Ranvier!".into())
}

#[tokio::main]
async fn main() {
    let app = Axon::simple().pipe(hello).build();
    // Setup HTTP server...
}
EOF
```

**Next steps**:
1. Read Ranvier Getting Started guide
2. Implement authentication as a Transition (see the auth comparison guide)
3. Build schematic incrementally
4. Visualize in VSCode Circuit view

---

#### Path 2: Existing Tower App 🔧

**Situation**: Production Tower app, want to add Ranvier features.

**Recommendation**: **Hybrid (Tower infrastructure + Ranvier business logic)**

**Why**:
- ✅ Don't break working code
- ✅ Gradual adoption (low risk)
- ✅ Reuse existing Tower layers (CORS, auth, tracing)
- ✅ Get Ranvier benefits for new features only

**Migration strategy**:
<!-- docs-snippet
use ranvier::prelude::*;
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, trace::TraceLayer, validate_request::ValidateRequestHeaderLayer};
struct Response { body: String }
impl Response {
    fn new(body: String) -> Self { Self { body } }
}
#[derive(Debug)]
struct Error;
fn existing_auth_check(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct tower_router;
fn _example() {
@@block@@
}
-->

```rust
// Week 1: Keep ALL Tower layers, add Ranvier for ONE new endpoint
let existing_tower_app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(ValidateRequestHeaderLayer::custom(existing_auth_check))
    .layer(TraceLayer::new_for_http())
    .service(tower_router);  // Keep existing

// Add Ranvier handler for new feature
#[transition]
async fn new_feature(_input: ()) -> Outcome<Response, Error> {
    // New code uses Ranvier
    Outcome::next(Response::new("new feature".to_string()))
}

// Week 2-4: Convert more endpoints to Ranvier
// Week 5+: Optionally convert Tower auth to Ranvier Transition
```

**Trade-off**:
- ⚠️ Mixed paradigms (Tower + Ranvier) — acceptable during migration
- ⚠️ Tower layers not in Schematic — only Ranvier parts visualized
- ✅ Zero disruption to production

---

#### Path 3: actix-web or Axum Integration 🔌

**Situation**: Using actix-web or Axum, want Ranvier's visualization/composition.

**Recommendation**: **Embed Ranvier transitions inside framework handlers**

**actix-web example**:
```rust
use actix_web::{web, App, HttpServer, HttpResponse};
use ranvier::prelude::*;

// Ranvier transition
#[transition]
async fn process(body: String) -> Outcome<String, String> {
    // Business logic
    Outcome::next(body.to_uppercase())
}

// actix handler calls Ranvier
async fn actix_handler(body: String) -> HttpResponse {
    let pipeline = Axon::typed::<String, String>("uppercase").then(process);
    let mut bus = Bus::new();
    match pipeline.execute(body, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => {
            HttpResponse::Ok().body(result)
        }
        _ => HttpResponse::InternalServerError().body("pipeline did not complete"),
    }
}

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    HttpServer::new(|| {
        App::new().route("/", web::post().to(actix_handler))
    }).bind("127.0.0.1:8080")?.run().await
}
```

**Axum example**:
<!-- docs-snippet
use ranvier::prelude::*;
#[transition]
async fn process(body: String) -> Outcome<String, String> { todo!(); }
-->

```rust
use axum::{Router, routing::post, extract::State};
use std::sync::Arc;

// Ranvier pipeline as shared state
#[tokio::main]
async fn main() -> std::io::Result<()> {
    let pipeline = Arc::new(Axon::typed::<String, String>("uppercase").then(process));

    let app = Router::new()
        .route("/", post(axum_handler))
        .with_state(pipeline);

    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, app).await
}

async fn axum_handler(State(pipeline): State<Arc<Axon<String, String, String>>>, body: String) -> String {
    let mut bus = Bus::new();
    match pipeline.execute(body, &(), &mut bus).await {
        ExecutionReport::Unpersisted { result: Outcome::Next(result), .. } => result,
        _ => "pipeline did not complete".to_string(),
    }
}
```

**Benefits**:
- ✅ Keep actix/Axum routing, middleware, extractors
- ✅ Use Ranvier for complex business logic (visualized)
- ✅ Best of both worlds

---

#### Path 4: Complex Business Logic Only 🧠

**Situation**: You have complex workflows (multi-step processing, state machines, saga patterns).

**Recommendation**: **Ranvier for business logic, any HTTP framework for serving**

**Example use cases**:
- **Order processing**: validate → check inventory → calculate tax → apply discount → charge → ship
- **Document pipeline**: upload → OCR → extract data → validate → enrich → store
- **Multi-factor auth**: check password → verify SMS → check device → create session

**Why Ranvier shines**:
- ✅ Visualize entire flow (7+ steps clear in Schematic)
- ✅ Test each step independently
- ✅ Parallel execution (`.parallel()`)
- ✅ Easy to add/remove steps

**Pattern**:
<!-- docs-snippet
use ranvier::prelude::*;
use std::sync::Arc;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order;
#[transition]
async fn validate_order(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn check_inventory(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn check_fraud(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn calculate_tax(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn apply_discount(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn charge_payment(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn create_shipment(order: Order) -> Outcome<Order, String> { todo!(); }
#[transition]
async fn send_confirmation(order: Order) -> Outcome<Order, String> { todo!(); }
fn _example() {
@@block@@
}
-->

```rust
// Complex business logic in Ranvier
let order_pipeline = Axon::typed::<Order, String>("order")
    .then(validate_order)
    .parallel(
        vec![Arc::new(check_inventory), Arc::new(check_fraud)],
        ParallelStrategy::AllMustSucceed,
    )
    .then(calculate_tax)
    .then(apply_discount)
    .then(charge_payment)
    .then(create_shipment)
    .then(send_confirmation);

// Serve with any HTTP framework
// - Hyper: ranvier-http
// - Axum: State(Arc::new(order_pipeline))
// - actix: web::Data<Axon<..>>
// - Tower: ServiceBuilder::service(ranvier_adapter)
```

---

### 6.3. Special Cases

#### Case A: "I just need CORS/auth, not complex workflows"

**Answer**: Use **Tower/actix/Axum directly** (don't use Ranvier)

Ranvier adds value when you have:
- Multi-step workflows
- Need for visualization
- Complex state management

For simple CORS/auth, ecosystem tools are simpler:
<!-- docs-snippet
use tower::ServiceBuilder;
use tower_http::{cors::CorsLayer, validate_request::ValidateRequestHeaderLayer};
fn require_secret_token(request: &mut http::Request<hyper::body::Incoming>) -> Result<(), http::Response<String>> {
    todo!()
}
#[derive(Clone)]
struct simple_handler;
fn _example() {
@@block@@
}
-->

```rust
// Just use Tower
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(ValidateRequestHeaderLayer::custom(require_secret_token))
    .service(simple_handler);
```

#### Case B: "Team doesn't know Ranvier OR Tower"

**Answer**: **Start with Ranvier** (learn one paradigm, not two)

Tower has a steeper learning curve (the Service trait, the Layer trait, middleware ordering).
Ranvier's Transition macro is simpler:
<!-- docs-snippet ignore pseudo: outline with `{ ... }` bodies comparing the shape of a Transition and a hand-written Tower Service -->

```rust
// Ranvier: Simple
#[transition]
async fn my_logic(input: Input) -> Outcome<Output, Error> { ... }

// Tower: Complex
impl<S> Service<Request> for MyService<S> {
    type Response = Response;
    type Error = Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>>>>;
    fn call(&mut self, req: Request) -> Self::Future { ... }
}
```

#### Case C: "Microservices architecture"

**Answer**: **Ranvier for orchestration service, any framework for leaf services**

```mermaid
graph TD
    GW["API Gateway (Tower/Axum)<br/>← Simple routing"] --> ORC["Orchestrator (Ranvier)<br/>← Complex workflows, visualized<br/>- Multi-service calls<br/>- Saga pattern<br/>- Compensation logic"]
    ORC --> U[User]
    ORC --> P[Pay]
    ORC --> S[Ship]
    style U fill:#e8f5e9
    style P fill:#e8f5e9
    style S fill:#e8f5e9
```

*← Simple CRUD (any framework)*

---

### 6.4. Summary: "When should I use Ranvier?"

| Your Situation | Use Ranvier? | Approach |
|----------------|--------------|----------|
| **New project, complex workflows** | ✅ YES | Pure Ranvier (Transition) |
| **New project, simple CRUD** | ⚠️ Maybe | Ranvier if you want visualization; otherwise simpler frameworks OK |
| **Existing Tower app** | ✅ YES | Hybrid (keep Tower, add Ranvier for new features) |
| **Existing actix/Axum app** | ✅ YES | Embed Ranvier in handlers |
| **Microservice orchestration** | ✅ YES | Ranvier for orchestrator |
| **Leaf CRUD services** | ❌ NO | Use simpler frameworks |
| **Just need CORS/basic auth** | ❌ NO | Tower/actix/Axum middleware is simpler |
| **Multi-step state machines** | ✅ YES | Ranvier's sweet spot |
| **Team new to Rust ecosystem** | ✅ YES | Learn Ranvier (simpler than Tower) |
| **Team expert in Tower** | ⚠️ Hybrid | Start with Tower + Ranvier hybrid |

**Default recommendation**: If in doubt and you have **any** multi-step logic, **use Ranvier**. The visualization alone justifies the investment.

---

## Code Examples

### Example 1: Pure Ranvier (Transition-based Authentication)

**Scenario**: Multi-step authentication with JWT validation, role checking, and audit logging.

**Why Ranvier way**: Complex flow benefits from Schematic visualization and testability.

<!-- docs-snippet
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request { authorization: Option<String>, path: String }
-->

```rust
use ranvier::prelude::*;
use jsonwebtoken::{decode, DecodingKey, Validation};
use serde::{Deserialize, Serialize};

// Domain types (JWT claims; Ranvier's AuthContext is stored in the Bus)
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Claims {
    sub: String,
    roles: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, thiserror::Error)]
enum AuthError {
    #[error("Missing authorization header")]
    MissingHeader,
    #[error("Invalid token: {0}")]
    InvalidToken(String),
    #[error("Unauthorized: requires role {0}")]
    Unauthorized(String),
}

// Transition 1: Extract and validate JWT
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Extract Authorization header
    let Some(header) = req.authorization.as_deref() else {
        return Outcome::fault(AuthError::MissingHeader);
    };
    let Some(token) = header.strip_prefix("Bearer ") else {
        return Outcome::fault(AuthError::InvalidToken("Invalid format".into()));
    };

    // Validate JWT
    let secret = std::env::var("JWT_SECRET").expect("JWT_SECRET not set");
    let key = DecodingKey::from_secret(secret.as_bytes()).expect("JWT_SECRET is a valid HMAC key");
    let claims = match decode::<Claims>(token, &key, &Validation::default()) {
        Ok(data) => data.claims,
        Err(e) => return Outcome::fault(AuthError::InvalidToken(e.to_string())),
    };

    // Store AuthContext in the Bus for downstream transitions
    bus.insert(AuthContext::new(claims.sub, claims.roles, AuthScheme::Bearer));
    Outcome::next(req)
}

// Transition 2: Check role-based authorization
#[transition]
async fn authorize_admin(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    // Read AuthContext from the Bus
    match bus.get_cloned::<AuthContext>() {
        Ok(auth) if auth.roles.iter().any(|role| role == "admin") => Outcome::next(req),
        _ => Outcome::fault(AuthError::Unauthorized("admin".into())),
    }
}

// Transition 3: Audit log (optional)
#[transition]
async fn audit_log(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> {
    if let Ok(auth) = bus.get_cloned::<AuthContext>() {
        tracing::info!(
            user_id = %auth.subject,
            path = %req.path,
            "Authenticated request"
        );
    }
    Outcome::next(req)
}

// Transition 4: Business logic
#[transition]
async fn protected_handler(_req: Request, bus: &mut Bus) -> Outcome<String, AuthError> {
    let Ok(auth) = bus.get_cloned::<AuthContext>() else {
        return Outcome::fault(AuthError::MissingHeader);
    };
    Outcome::next(format!("Hello, {}! Roles: {:?}", auth.subject, auth.roles))
}

// Compose pipeline
fn main() {
    let admin_pipeline = Axon::typed::<Request, AuthError>("admin")
        .then(authenticate)
        .then(authorize_admin)
        .then(audit_log)
        .then(protected_handler);

    // Visualize in VSCode:
    // authenticate → authorize_admin → audit_log → protected_handler
    //                  ↓ (if unauthorized)
    //                401 Unauthorized
}
```

**Benefits**:
- ✅ **Visualization**: See auth flow in Schematic (4 nodes)
- ✅ **Testing**: Mock AuthContext in Bus, test each Transition independently
- ✅ **Composition**: Easily add new steps (e.g., `check_subscription` between `authorize` and `handler`)
- ✅ **Type safety**: Compiler ensures auth→handler pipeline is valid

### Example 2: Tower Integration (Ecosystem Way)

**Scenario**: Simple API key validation using Tower's existing ecosystem.

**Why Tower way**: Reuse battle-tested `tower-http::auth`, team already knows Tower.

<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone)]
struct ranvier_handler;
-->

```rust
use tower::ServiceBuilder;
use tower_http::validate_request::ValidateRequestHeaderLayer;
use http::{Request, Response, StatusCode};
use hyper::body::Incoming;

// Tower request validator
fn validate_api_key(request: &mut Request<Incoming>) -> Result<(), Response<String>> {
    let key = request.headers()
        .get("X-API-Key")
        .and_then(|value| value.to_str().ok());

    if key != Some("secret-key-123") {
        let mut response = Response::new("Invalid API key".to_string());
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        return Err(response);
    }

    Ok(())
}

// Ranvier handler (business logic)
#[transition]
async fn business_logic(_req: ()) -> Outcome<String, String> {
    // Tower already validated API key
    Outcome::next("Authenticated!".to_string())
}

fn main() {
    // Tower handles auth (not in Schematic)
    // ranvier_handler: your Tower service that runs a Ranvier Axon
    // (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))
    let app = ServiceBuilder::new()
        .layer(ValidateRequestHeaderLayer::custom(validate_api_key))
        .service(ranvier_handler);

    // Ranvier handles business logic (in Schematic)
}
```

**Trade-offs**:
- ✅ **Ecosystem reuse**: Tower's `RequireAuthorizationLayer` is production-tested
- ✅ **Team knowledge**: If team knows Tower, no learning curve
- ❌ **No visualization**: Tower layer is opaque in Schematic
- ❌ **Limited composition**: Can't insert steps between "validate" and "handle" easily

### Example 3: Hybrid Approach (Best of Both Worlds)

**Scenario**: Use Tower for infrastructure (CORS, rate limiting), Ranvier for business logic (authentication, authorization).

**Why hybrid**: Leverage Tower's infrastructure layers + Ranvier's visualization for business logic.

<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AuthError { Unauthorized }
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn authorize_admin(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn audit_log(req: Request, bus: &mut Bus) -> Outcome<Request, AuthError> { todo!(); }
#[transition]
async fn protected_handler(req: Request, bus: &mut Bus) -> Outcome<String, AuthError> { todo!(); }
#[derive(Clone)]
struct ranvier_handler;
fn _example() {
@@block@@
}
-->

```rust
use std::time::Duration;
use tower::{ServiceBuilder, limit::RateLimitLayer};
use tower_http::cors::CorsLayer;

// Ranvier handles business logic (visualized)
let admin_pipeline = Axon::typed::<Request, AuthError>("admin")
    .then(authenticate)
    .then(authorize_admin)
    .then(audit_log)
    .then(protected_handler);
// ranvier_handler: your Tower service that runs a Ranvier Axon
// (your Tower adapter (an `AxonService`-style wrapper that runs the Axon))

// Tower handles infrastructure
let app = ServiceBuilder::new()
    .layer(CorsLayer::permissive())  // Infrastructure: CORS
    .layer(RateLimitLayer::new(100, Duration::from_secs(60)))  // Infrastructure: Rate limit
    .service(ranvier_handler);
```

**Visualization in VSCode**:
```
Tower Layers (hidden):
  ├─ CORS
  └─ Rate Limit
      ↓
Ranvier Pipeline (visualized):
  authenticate → authorize → audit_log → protected_handler
```

**Best for**:
- Existing Tower apps adding Ranvier incrementally
- Teams that want infrastructure from Tower, business logic visualization from Ranvier
- Production apps that need battle-tested CORS/rate limiting + custom auth flows

### Example 4: Real-World Pattern (E-commerce Order Processing)

**Full Ranvier way** for complex business logic:

<!-- docs-snippet
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Discount(u8);
impl Discount {
    fn percent(value: u8) -> Self { Discount(value) }
    fn none() -> Self { Discount(0) }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Order { discount: Option<Discount> }
impl Order {
    fn with_discount(self, discount: Discount) -> Self { Order { discount: Some(discount) } }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ShipmentId(String);
#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum AppError { Invalid }
fn _example() {
@@block@@
}
-->

```rust
#[transition]
async fn authenticate(req: Request, bus: &mut Bus) -> Outcome<Request, AppError> { todo!(); }

#[transition]
async fn parse_order(req: Request, bus: &mut Bus) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn check_inventory(order: Order) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn calculate_tax(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> {
    // Tax rate depends on user's location (AuthContext from the Bus)
    todo!()
}

#[transition]
async fn apply_discount(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> {
    // VIP users get 10% off
    let is_vip = bus
        .get_cloned::<AuthContext>()
        .is_ok_and(|auth| auth.roles.iter().any(|role| role == "vip"));
    if is_vip {
        Outcome::next(order.with_discount(Discount::percent(10)))
    } else {
        Outcome::next(order.with_discount(Discount::none()))
    }
}

#[transition]
async fn charge_payment(order: Order, bus: &mut Bus) -> Outcome<Order, AppError> { todo!(); }

#[transition]
async fn create_shipment(order: Order, bus: &mut Bus) -> Outcome<ShipmentId, AppError> { todo!(); }

let pipeline = Axon::typed::<Request, AppError>("checkout")
    .then(authenticate)
    .then(parse_order)
    .then(check_inventory)
    .then(calculate_tax)
    .then(apply_discount)
    .then(charge_payment)
    .then(create_shipment);
```

**Schematic visualization**:
```
authenticate → parse_order → check_inventory → calculate_tax → apply_discount
  → charge_payment → create_shipment
```

**Why Ranvier shines here**:
- **Complex flow**: 7 steps sharing request context through the Bus
- **Visualization**: See entire order flow in VSCode Circuit view
- **Testing**: Mock each step independently (inventory check, tax calculation, payment)
- **Debugging**: If shipment fails, trace back through Schematic to see which step passed what data

---

## Summary

**Opinionated Core**:
- Transition/Outcome/Bus/Schematic are non-negotiable
- This is Ranvier's identity and value proposition

**Flexible Edges**:
- Integrate with Tower, actix, Axum, or any Rust library
- Gradual migration and ecosystem compatibility

**When in doubt**: Start with the Ranvier way (Transition-based). If you hit a specific limitation or have existing infrastructure, integrate ecosystem tools.

---

## Related Documents

- [DESIGN_PRINCIPLES.md](DESIGN_PRINCIPLES.md) — Architecture decision records (ADR)
- [Examples Explorer](https://ranvier.studio/docs/examples-interactive) — browse runnable example packages including auth flows
- [Auth Comparison](https://ranvier.studio/docs/auth-comparison) — Transition vs Tower comparison
- [Web Integration Guides](https://ranvier.rs/guides/integration) — Tower/actix/Axum guides

---

## Feedback

This philosophy document evolves with the framework. If you have feedback or questions:
- Open an issue: https://github.com/ranvier-rs/ranvier/issues
- Join discussions: https://github.com/ranvier-rs/ranvier/discussions

---

*This document is part of Ranvier v0.33.0. Last updated: 2026-03-15.*
