# Migration Guide

---

# 0.58 → 0.59

The removal of `ranvier-openapi`, announced in 0.58, does not happen. The crate is designed anew.

**Outputs of `*_json_out` routes need `JsonSchema`.** Add `schemars::JsonSchema` to the derives of the type and of the
types inside it. Types of other crates have a `schemars` feature (`uuid1`, `chrono04`, `rust_decimal1`); otherwise name a
type that looks the same in JSON: `#[schemars(with = "String")]`.

**`ranvier-openapi`:**

| 0.58 | 0.59 |
|---|---|
| `.summary(method, path, text)` | `RouteSpec::new(path).summary(text)` where the route is registered |
| `.json_response_schema::<T>(method, path)` | register the route with `*_json_out`, or `RouteSpec::responds::<T>(status, text)` |
| `.json_request_schema::<T>(method, path)` | register the route with `post_typed` and the like |
| `.build()` | `.build()?` |
| `.build_json()`, `.build_pretty_json()` | `.build()?.into_value()`, `.build()?.to_json()` |
| `.with_problem_detail_errors()` for errors of the framework | `.with_framework_errors()`; the framework answers `{"error": "..."}` |
| `swagger_ui_html(url, title)` | open the document in an editor or viewer, or serve a page of your own with a fixed version of the viewer |
| `x-ranvier` | `ingress.route_descriptors()` |

Operation ids changed (`get_users__id` is now `getUsersById`), so the function names of a generated client do too. Set
the old ones with `RouteSpec::id` to keep them.

**`HttpRouteDescriptor`:** `route.body_schema` is `route.body_schema()`.

**Query strings:** a repeated key now fills a `Vec` in `Query<T>`; before, it was an error.

---

# 0.57 → 0.58

0.58 removes what 0.53 announced, earlier than the 90 days the notice gave. The store format does not change; traces
written by 0.57 continue. The [CHANGELOG](CHANGELOG.md) is the full list.

| Removed | Use instead |
|---|---|
| `ranvier-test` (`TestBus`, `TestAxon`, assertion macros) | `Bus::new()` and `Axon::execute`, or `ranvier_runtime::AxonTestKit`, in ordinary `#[tokio::test]` tests |
| `ranvier-compliance` (`Sensitive<T>`, `PiiDetector`, erasure and encryption hooks) | a dedicated data-protection library, or a redacting type of your own. Do not pass one that serializes to a placeholder between steps: a resumed step would receive the placeholder |
| `ranvier_runtime::llm` | call the client of your model from an ordinary `Transition` |
| `ranvier_runtime::distributed`, `ranvier_runtime::cluster`, `ranvier_core::cluster` | the client of your lock or leader-election service |
| `ExecutionMode::Singleton`, `Axon::with_execution_mode` | take the lock around the call, as below. `Local` is the default, so a call that set it can go |

`Singleton` skipped an execution while another process held the lock. With PostgreSQL, an advisory lock does the same:

```sql
-- on one connection that stays open for the whole execution
SELECT pg_try_advisory_lock(hashtextextended('nightly-settlement', 0));  -- false: skip this run
-- run the Axon
SELECT pg_advisory_unlock(hashtextextended('nightly-settlement', 0));
```

The lock belongs to the session: take a connection out of the pool, run both statements on it, and do not use a pooler
in transaction mode. It is released when the connection ends, so a crashed process does not keep it. `Singleton` kept
its lock until the TTL passed, even after the execution had finished; if you relied on that as a minimum interval, record
the last run instead.

`Axon::schematic` is an `Arc<Schematic>`. Reading it is unchanged; use `axon.into_schematic()` or
`axon.schematic().clone()` for the value and `Arc::make_mut(&mut axon.schematic)` to change it. Check
`bus.insert(axon.schematic)`: it still compiles, but inserts the `Arc`.

The notice that 0.59 removes `ranvier-openapi` was withdrawn on 2026-12-28; see 0.58 → 0.59.

---

# 0.56 → 0.57

Update if you run a trace again after a crash. Until 0.56 a trace that stopped directly behind a compensated step, or before
a `branch` marker or a `parallel` section, was started from its first step again, and its recorded effects ran twice. 0.57
continues it. Effects that were repeated before the update are not detected: a trace that was continued has more than one
`Enter` event, and its step results appear twice.

Nothing to change in most applications. The store format does not change; traces written by 0.56 continue, and 0.56 reads
those written by 0.57. The [CHANGELOG](CHANGELOG.md) is the full list.

- **`405` instead of `404`:** a request whose path has routes for other methods only is answered with `405` and `Allow`.
  Check tests and clients that expect `404` for a wrong method. A fallback still answers first.
- **`HEAD`:** answered by the `GET` route. Remove a `HEAD` route that only repeated it.
- **Path values:** code that compared `PathParams::get` with the raw request path to tell `%2F` from `%252F` can use
  `raw` or `decoded`.
- **Reports:** with a built-in store, a lost acknowledgement of an execution's last write is
  `Unconfirmed { operation: Result }`. Code that matches on `Terminal` or `Complete` should treat it the same way.
- **Stopped traces:** one that stopped between the branches of a `parallel` section and its join, or behind a step that
  returned a fault or a branch, is reported as `BlockedBeforeEffect { operation: RecoveryPayload }`. Nothing runs; an
  operator's jump with a payload continues it.
- **Your own `PersistenceStore`:** compiles and is called as before. Implement `append_batch` and return `true` from
  `supports_append_batch` to get the fewer writes; a store that wraps a built-in one has to forward both.

---

# 0.55 → 0.56

0.56 hands cross-cutting HTTP handling to tower layers and removes what 0.55 announced. Workflows, the journal, the
store format and the operations routes of the Inspector do not change. The [CHANGELOG](CHANGELOG.md) is the full list.

## Step 1: Dependencies

- Remove `ranvier-guard` and `ranvier-std`. In the facade, remove the features `guard` and `std`; `ranvier::guard`
  comes with `http`.
- Add `tower-http` 0.7 with the features you use.

## Step 2: Guards to layers

`AuthGuard` and `IdempotencyGuard` stay guards: change `use ranvier_guard::...` to `use ranvier_http::guard::...`.

| Before | After |
|---|---|
| `.guard(CorsGuard::new(config))` | `.layer(CorsLayer::new()...)`; `OPTIONS` is answered by the layer |
| `.guard(CompressionGuard::new())`, `.compression_layer()` | `.layer(CompressionLayer::new())` |
| `DecompressionGuard` | `.layer(RequestDecompressionLayer::new())` |
| `RequestSizeLimitGuard::new(n)` | `.layer(RequestBodyLimitLayer::new(n))` |
| `RequestIdGuard`, `.request_id_layer()` | `.layer(PropagateRequestIdLayer::x_request_id())` and, added after it, `.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))` |
| `SecurityHeadersGuard` | `.layer(SetResponseHeaderLayer::overriding(name, value))` per header |
| `AccessLogGuard` | `.layer(TraceLayer::new_for_http())`, which logs at `DEBUG`; set `make_span_with` and `on_response` to `Level::INFO` for the old level |
| `TimeoutGuard` | `.timeout_layer(duration)`, Ranvier's own cooperative limit |
| `RateLimitGuard`, `IpFilterGuard` | the proxy in front, or a layer of your own |

A layer covers every route. For one group of routes, build the group as its own ingress and pass its
`into_raw_service(resources)` to `fallback_service` of the outer one (its timeout and shutdown reach the inner routes),
or keep the check in a guard of your own.

## Step 3: Files

<!-- docs-snippet
fn _example(ingress: ranvier_http::HttpIngress<()>) {
@@block@@
let _ = ingress;
}
-->
```rust
use tower_http::services::{ServeDir, ServeFile};

let ingress = ingress.fallback_service(ServeDir::new("dist").fallback(ServeFile::new("dist/index.html")));
```

`ServeDir` answers a route that does not exist with the SPA shell, so give an API a distinct prefix and check for it
in the frontend.

## Step 4: Behavior to check

- An unauthenticated request with an invalid body gets `401`, not `400`.
- `QueryParams` values arrive decoded.
- `IdempotencyGuard` replays only successful responses, per route and user.
- A fault on a route without a typed body no longer shows its text in a release build.
- An `Axon` with a store records its own executions; a store handle on the `Bus` is no longer needed for that.
- An execution whose last step has a recorded result but no end completes on the next run instead of being refused.
- Faults of steps are logged under the target `ranvier_runtime::fault`; filter that target where refusals are ordinary.
- `OperatorAction::RerunStep.input` is an `Option`; `None` runs the step with the input its intent recorded.

---

# 0.16 → 0.17

This guide covers all changes needed when upgrading from Ranvier 0.16.x to 0.17.

## Quick Summary

Ranvier 0.17 focuses on **Developer Experience & Example Excellence**. It introduces new convenience types, HTTP naming changes, and expanded prelude re-exports. Most changes are additive.

**Required changes:**
1. Update version numbers in `Cargo.toml`
2. Rename two `HttpIngress` methods (if used)

**Optional improvements:**
- Adopt `SimpleAxon`, `TypedAxon`, or `InfallibleAxon` type aliases
- Use `RanvierError` instead of `String` for error types
- Use new `Html` response type and `Header`/`CookieJar` extractors

## Step 1: Update Dependencies

```toml
# Before (0.16.x)
ranvier-core = "0.16"
ranvier-runtime = "0.16"
ranvier-http = "0.16"

# After (0.17.x)
ranvier-core = "0.17"
ranvier-runtime = "0.17"
ranvier-http = "0.17"
```

## Step 2: HttpIngress Naming Changes (Required)

Two `HttpIngress` methods were renamed to remove the `with_` prefix:

```diff
 let app = Ranvier::http::<()>()
-    .with_active_intervention()
-    .with_policy_registry(registry);
+    .active_intervention()
+    .policy_registry(registry);
```

## Step 3: Adopt New Axon Aliases (Optional)

v0.17 introduces convenience type aliases in the runtime prelude:

<!-- docs-snippet
fn _example() {
@@block@@
}
-->

```rust
use ranvier_runtime::prelude::*;

// Before: explicit generics
let axon: Axon<String, String, String> = Axon::new("Demo");

// After: SimpleAxon (Error = String)
let axon: SimpleAxon<String, String> = Axon::new("Demo");

// Or: TypedAxon (Error = RanvierError)
let axon: TypedAxon<String, String> = Axon::new("Demo");

// Or: InfallibleAxon (Error = ranvier_core::Never) — for infallible pipelines
let axon: InfallibleAxon<String, String> = Axon::new("Demo");
```

## Step 4: Use RanvierError (Optional)

The core prelude now includes `RanvierError` — a serde-compatible error type:

<!-- docs-snippet
struct Input { name: String }
struct Output { name: String }
struct MyNode;
-->

```rust
use ranvier_core::prelude::*; // RanvierError now included

#[async_trait::async_trait]
impl Transition<Input, Output> for MyNode {
    type Error = RanvierError; // instead of String
    type Resources = ();

    async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Output, RanvierError> {
        if input.name.is_empty() {
            return Outcome::Fault(RanvierError::validation("input is invalid"));
        }
        Outcome::Next(Output { name: input.name })
    }
}
```

Variants: `Message(String)`, `NotFound(String)`, `Validation(String)`, `Internal(String)`.

## Step 5: New HTTP Features (Optional)

### Html response type

<!-- docs-snippet
use ranvier_core::Outcome;
fn _example() -> ranvier_core::Outcome<ranvier_http::Html, String> {
@@block@@
}
-->

```rust
use ranvier_http::Html;
// Returns text/html; charset=utf-8
Outcome::Next(Html("<h1>Hello</h1>".to_string()))
```

### Header extractor

<!-- docs-snippet ignore pseudo: the initializer is a placeholder comment, not an expression -->

```rust
use ranvier_http::Header;
let auth: Header = /* extracted from request */;
```

### CookieJar extractor

<!-- docs-snippet ignore pseudo: the initializer is a placeholder comment, not an expression -->

```rust
use ranvier_http::CookieJar;
let cookies: CookieJar = /* extracted from request */;
```

### Symmetric error handler methods

<!-- docs-snippet
use ranvier_http::prelude::*;
fn _example(
    ingress: HttpIngress<()>,
    create_axon: ranvier_runtime::Axon<(), String, String>,
    error_mapper: fn(&String) -> HttpResponse,
) -> HttpIngress<()> {
ingress
@@block@@
}
-->

```rust
// New: post_with_error, put_with_error, delete_with_error, patch_with_error
.post_with_error("/items", create_axon, error_mapper)
```

## Step 6: Expanded Preludes

**Core prelude additions:**
- `ResourceRequirement` — was available but not in prelude
- `EdgeType` — was available but not in prelude
- `RanvierError` — new error type

**Runtime prelude additions:**
- `ExecutionMode` — was available but not in prelude
- `BoxFuture` — was available but not in prelude
- `SimpleAxon`, `TypedAxon`, `InfallibleAxon` — new type aliases

## Full Change Log

See the 0.17 entries in [CHANGELOG](CHANGELOG.md) for the complete list.

---

# 0.15 → 0.16

This guide covers all changes needed when upgrading from Ranvier 0.15.x to 0.16.

---

## Quick Summary

Ranvier 0.16 is primarily a **stability release**. The API has been frozen since v0.10 and no major breaking changes are introduced. The upgrade is straightforward for most users.

**Required changes:**
1. Update version numbers in `Cargo.toml`
2. Remove usage of deprecated items (if any)
3. Ensure `Serialize + DeserializeOwned` bounds on Axon type parameters

**No changes needed if:**
- You are already on 0.15.x and not using deprecated APIs
- Your Axon type parameters already satisfy serde bounds

---

## Step 1: Update Dependencies

Update all `ranvier-*` dependencies in your `Cargo.toml`:

```toml
# Before (0.15.x)
ranvier-core = "0.15"
ranvier-runtime = "0.15"
ranvier-http = "0.15"

# After (0.16.x)
ranvier-core = "0.16"
ranvier-runtime = "0.16"
ranvier-http = "0.16"
```

If you use `ranvier-kit` (the convenience facade), updating it alone is sufficient:

```toml
ranvier-kit = "0.16"
```

---

## Step 2: Deprecated API Removal

### `static_gen::StaticNode` → `StaticAxon`

<!-- docs-snippet ignore historical: the removed StaticNode API -->

```rust
// Before
use ranvier_core::static_gen::StaticNode;
let node = StaticNode::new("label", value);
```

```rust
// After: implement the StaticAxon trait
use ranvier_core::{Bus, Outcome, StaticAxon};

struct LandingPage;

impl StaticAxon for LandingPage {
    type Output = String;
    type Error = anyhow::Error;

    fn name(&self) -> &'static str {
        "landing_page"
    }

    fn generate(&self, _bus: &mut Bus) -> anyhow::Result<Outcome<String, anyhow::Error>> {
        Ok(Outcome::Next("Welcome".to_string()))
    }
}
```

### `read_json_file` / `write_json_file`

These internal utility functions have been made `pub(crate)`. If you were using them, replace with direct `serde_json` calls:

<!-- docs-snippet ignore historical: the 0.15 public read_json_file helper -->

```rust
// Before
use ranvier_core::read_json_file;
let data = read_json_file("config.json")?;
```

<!-- docs-snippet
#[derive(serde::Deserialize)]
struct MyConfig { name: String }
fn _example() -> anyhow::Result<()> {
@@block@@
Ok(())
}
-->

```rust
// After
let content = std::fs::read_to_string("config.json")?;
let data: MyConfig = serde_json::from_str(&content)?;
```

---

## Step 3: Axon Serde Bounds

`Axon<In, Out, E, Res>` requires all type parameters (except `Res`) to implement `Serialize + DeserializeOwned`. This has been the case since 0.15.0 but is now strictly enforced.

**Common issues:**

| Type | Problem | Fix |
|---|---|---|
| `std::convert::Infallible` | Not `Serialize` | Use `String` for error type |
| `&'static str` | Not `DeserializeOwned` | Use `String` for output type |
| Custom types | Missing derives | Add `#[derive(Serialize, Deserialize)]` |

<!-- docs-snippet ignore historical: pre-0.16 error type that no longer satisfies the Axon serde bounds -->

```rust
// Before (won't compile)
Axon::<(), (), Infallible, ()>::new("MyFlow")
```

<!-- docs-snippet
use ranvier_runtime::Axon;
fn _example() -> Axon<(), (), String, ()> {
@@block@@
}
-->

```rust
// After
Axon::<(), (), String, ()>::new("MyFlow")
```

For transitions:

<!-- docs-snippet ignore historical: pre-0.16 transition shape (Infallible error, &'static str output) -->

```rust
// Before
impl Transition<(), &'static str> for MyTransition {
    type Error = Infallible;
    // ...
}
```

<!-- docs-snippet
use ranvier_core::prelude::*;
struct MyTransition;
-->

```rust
// After
#[async_trait::async_trait]
impl Transition<(), String> for MyTransition {
    type Error = String;
    type Resources = ();

    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::next("result".to_string())
    }
}
```

---

## Step 4: Rust Edition

Ranvier 0.16 requires **Rust 1.93.0+** with **Edition 2024**. Update your `Cargo.toml`:

```toml
[package]
edition = "2024"
rust-version = "1.93.0"
```

**Edition 2024 changes that may affect your code:**
- `std::convert::Infallible` is no longer in the prelude — add `use std::convert::Infallible;` if needed
- Let-chain syntax is stable

---

## Step 5: Workspace Lints (Optional)

If you maintain a workspace, consider adopting Ranvier's lint configuration:

```toml
[workspace.lints.clippy]
type_complexity = "allow"       # Tower service signatures
too_many_arguments = "allow"    # Runtime execution functions
collapsible_if = "allow"        # Edition 2024 pattern
result_large_err = "allow"      # HttpResponse is large
should_implement_trait = "allow" # SSE builder pattern
large_enum_variant = "allow"    # Trigger enum variants
```

Per-crate:
```toml
[lints]
workspace = true
```

---

## Extension Crate Compatibility

All extension crates are version-synchronized. When upgrading, update all `ranvier-*` dependencies to 0.16 simultaneously.

| Crate | 0.15 → 0.16 Changes |
|---|---|
| `ranvier-core` | Deprecated items removed |
| `ranvier-runtime` | No API changes |
| `ranvier-http` | No API changes |
| `ranvier-guard` | No API changes |
| `ranvier-auth` | No API changes |
| `ranvier-session` | No API changes |
| `ranvier-db` | No API changes |
| `ranvier-observe` | No API changes |
| `ranvier-openapi` | No API changes |
| `ranvier-grpc` | No API changes |
| `ranvier-graphql` | No API changes |
| `ranvier-job` | No API changes |
| All others | No API changes |

---

## Getting Help

- [GitHub Issues](https://github.com/ranvier-rs/ranvier/issues) — Bug reports and feature requests
- [CONTRIBUTING.md](./CONTRIBUTING.md) — How to contribute
