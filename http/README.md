# Ranvier HTTP (`ranvier-http`)

> **The Ingress:** Hyper 1.0 native HTTP adapter for Ranvier.

> **Removed in 0.56 (announced in 0.55):** HTTP/3, htmx, askama templates, static file and SPA serving, multipart,
> WebSocket sessions, pagination, `request_id_layer` and `compression_layer`. 0.56 accepts tower layers and a fallback
> tower service instead. JSON routes, extraction, validation, SSE, streaming, health endpoints and the cooperative
> `timeout_layer` stay. See the [CHANGELOG](../docs/CHANGELOG.md).

## 🎯 Purpose

`ranvier-http` bridges the gap between raw HTTP requests and Ranvier `Axon` circuits. It allows you to expose your business logic as a high-performance HTTP service with minimal boilerplate.

## 🔑 Key Components

- **`RanvierService`**: Implements `hyper::service::Service` for low-level adapter use.
- **`Ranvier` Builder**: The entry point for the "Flat API" (`Ranvier::http()`).
- **Input Converters**: Logic to map incoming `http::Request` to your circuit's `Input` type.
- **Static Asset APIs**: Explicit file-backed delivery via `serve_assets()` and `serve_spa_shell()`, with `serve_dir()` / `spa_fallback()` kept as compatibility shims.

## 🚀 Usage

<!-- docs-snippet
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
@@block@@
Ok(())
}
-->

```rust
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;

#[derive(Clone)]
struct Hello;

#[async_trait::async_trait]
impl Transition<(), String> for Hello {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        _state: (),
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<String, Self::Error> {
        Outcome::next("hello".to_string())
    }
}

Ranvier::http::<()>()
    .bind("127.0.0.1:3000")
    .get_json_out("/", Axon::simple::<String>("hello").then(Hello))
    .run(())
    .await?;
```

## Opt-In DTO Validation

Enable the `validation` feature when a typed JSON request should be validated
before it reaches a `Transition`:

```toml
[dependencies]
ranvier-http = { version = "0.55", features = ["validation"] }
validator = { version = "0.21", features = ["derive"] }
```

<!-- docs-snippet
fn _example() {
#[derive(Clone)]
struct AppState;
let create_user_circuit: Axon<CreateUser, String, String, AppState> = todo!();
@@block@@
}
-->

```rust
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use validator::Validate;

#[derive(Clone, Serialize, Deserialize, JsonSchema, Validate)]
struct CreateUser {
    #[validate(length(min = 3, max = 32))]
    #[schemars(length(min = 3, max = 32), regex(pattern = "^[a-z][a-z0-9_]+$"))]
    username: String,

    #[validate(email)]
    #[schemars(email)]
    email: String,
}

Ranvier::http::<AppState>()
    .post_validated_json_out("/users", create_user_circuit);
```

`post_validated_json_out`, `put_validated_json_out`, and
`patch_validated_json_out` return `422 Unprocessable Entity` with a stable
field-error JSON body when `validator::Validate` fails. Invalid JSON remains a
`400 Bad Request`. Existing `post_typed_json_out` routes remain schema-only and
do not require `Validate`, even when the feature is enabled.

For lower-level extractor code, use `ValidatedJson<T>` when validation should
run. `Json<T>` remains parse-only so enabling the `validation` feature does not
break existing extractor users through Cargo feature unification.

Runtime validation and OpenAPI metadata are related but not identical:
`#[validate(...)]` enforces server behavior, while `#[schemars(...)]` enriches
the generated schema consumed by OpenAPI, Orval, Zod, or similar tools. Custom
or cross-field validators may remain server-only when they cannot be expressed
as JSON Schema constraints.

## Examples

- [`hello-world`](../examples/hello-world/) — HTTP ingress baseline
- [`hello-world`](../examples/hello-world/) — HTTP ingress baseline
- [`large_api_demo`](examples/large_api_demo.rs) — grouped-route guard visibility + `route_descriptors()` proof

## Route / Guard Introspection

`route_descriptors()` now exports the effective guard stack for each route in
execution order. This keeps guard visibility explicit even when routes are
grouped or additional per-route guards are attached.

<!-- docs-snippet
use ranvier_guard::prelude::*;
use ranvier_http::prelude::*;
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
@@block@@
}
-->

```rust
let ingress = Ranvier::http::<()>()
    .guard(AccessLogGuard::<()>::new())
    .group("/api", |g| {
        g.guard(RequestIdGuard::<()>::new())
            .get_json_out("/status", status_circuit)
    });

for route in ingress.route_descriptors() {
    println!("{} {}", route.method(), route.path_pattern());
    for guard in route.guard_descriptors() {
        println!("  - {} {:?}", guard.name(), guard.scope());
    }
}
```

## When To Use `group()`

Use `group()` when routes share a stable prefix and a shared guard/policy
context that would otherwise be repeated across many registrations.

Prefer plain route registration when:

- there are only one or two routes under the prefix
- the routes do not actually share guard semantics
- nesting would make the effective route/guard surface harder to explain than a
  flat list

If `route_descriptors()` becomes harder to read after grouping, the grouping is
probably too deep or too broad for Ranvier's explicitness goals.

## MSRV

- Rust `1.93.0` or newer (Edition 2024).

## Default IAM failure responses

The default RanvierService mapper reserves these exact framework event labels:

| Event | HTTP status |
|---|---:|
| iam.missing_token, iam.verification_failed |401|
| iam.policy_denied |403|
| iam.context_clear_failed, iam.context_write_denied, iam.verifier_panicked |500|

Responses contain fixed `kind: iam`, `event_type` and `error` fields; arbitrary
failure payloads are discarded. IAM failures use Cache-Control: no-store;401
adds WWW-Authenticate: Bearer. Other Emit labels retain202 and their application
payloads, including unrelated iam-prefixed events. Durability rejection is checked
before domain mapping. with_response_mapper replaces this behavior; custom mappers
must define appropriate authentication scheme, denial and infrastructure status
handling. A verifier panic is an infrastructure failure, not invalid credentials
or permission to retry a possibly poisoned verifier. Runtime panic-hook privacy,
issuer/audience, tenant membership and production key/revocation policy remain
separate responsibilities. This change belongs to the API B release cohort.

High-level ordinary Axon ingress applies the same reserved IAM failures before
route-specific response mapping, including typed JSON and fallback responses.
Durability and cancellation rejection still take precedence. StreamingAxon uses
a separate execution path without the ordinary Axon IAM handle; configure its
explicit ingress guards and validate that authentication boundary separately.
Custom response extractors/transforms and response mappers remain application
policy and require their own audit.
