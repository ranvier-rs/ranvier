# Ranvier HTTP (`ranvier-http`)

> **The Ingress:** a thin HTTP entrance for Ranvier workflows, on hyper with tower layers.

## Purpose

`ranvier-http` connects HTTP requests to `Axon` circuits and serves the rest of the backend around them. It owns
routing, extraction, validation, the mapping of an `Outcome` to a response, SSE, health endpoints and graceful
shutdown. Cross-cutting request handling belongs to tower layers, which the application chooses.

## Key Components

- **`Ranvier::http()`** returns the `HttpIngress` builder: routes, groups, guards, layers, `run`.
- **`HttpIngress::layer`** wraps the whole service, 404 and health endpoints included, in a tower layer.
- **`HttpIngress::fallback_service`** answers what no route matched with a tower service, for example files.
- **`ranvier_http::guard`** has the two guards that put domain facts on the Bus: `AuthGuard` and `IdempotencyGuard`.
- **`RanvierService`** adapts one circuit to `hyper::service::Service`.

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
ranvier-http = { version = "0.59", features = ["validation"] }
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

The limits of `#[validate(...)]` (length, range, email, url) are part of the
JSON Schema of the type, and through it of the OpenAPI document and of a
generated Zod schema. `#[schemars(...)]` adds what the schema should say
besides, such as the pattern above. Custom and cross-field validators stay on
the server.

## Describe a route

Every method that registers a route takes a path or a `RouteSpec`. The spec
declares the types of the query string and the path parameters, and what a
client should know besides:

<!-- docs-snippet
use ranvier_http::prelude::*;
use schemars::JsonSchema;
use serde::Deserialize;
fn _example(find_order: ranvier_runtime::Axon<(), String, String>) {
@@block@@
let _ = ingress;
}
-->

```rust
#[derive(Deserialize, JsonSchema)]
struct OrderPath {
    id: u32,
}

#[derive(Deserialize, JsonSchema)]
struct OrderQuery {
    #[serde(default)]
    with_items: bool,
}

let ingress = Ranvier::http::<()>().get_json_out(
    RouteSpec::new("/orders/:id")
        .path_params::<OrderPath>()
        .query::<OrderQuery>()
        .summary("One order"),
    find_order,
);
```

The request is decoded with these types after the guards accepted it. The
workflow reads them from the Bus as `Path<OrderPath>` and `Query<OrderQuery>`;
a request that does not fit answers `400` before the workflow starts. A
repeated key fills a `Vec`.

The output of a `*_json_out` route needs `schemars::JsonSchema`, so that the
route knows what it answers with.
[`ranvier-openapi`](../extensions/openapi/README.md) makes an OpenAPI document
from these contracts, and from that the types of a frontend are generated.

## Errors in your own format

The `*_with_error` routes map the Axon's error to a response; `route_method_typed_with_error` does the same for a
route with a typed JSON body. Ranvier's own errors (a guard rejection, a body that cannot be parsed or is too large, a
deadline) carry `ErrorMessage` as a response extension, so one layer gives them the same format.

<!-- docs-snippet
fn _example() {
@@block@@
let _ = ingress;
}
-->
```rust
use ranvier_http::prelude::*;
use ranvier_http::{Body, Json};
use tower::util::MapResponseLayer;

let own_format = MapResponseLayer::new(|response: http::Response<Body>| {
    let Some(ErrorMessage(message)) = response.extensions().get() else {
        return response;
    };
    let body = Json(serde_json::json!({ "success": false, "message": message }));
    (response.status(), body).into_response().map(Body::new)
});
let ingress = Ranvier::http::<()>().layer(own_format);
```

## Layers

`layer` takes any tower layer. The layer added last is the outermost one: it sees the request first and the response
last. A layer error that is not turned into a response becomes a plain `500`.

<!-- docs-snippet
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
@@block@@
let _ = ingress;
}
-->

```rust
use http::StatusCode;
use ranvier_http::prelude::*;
use std::time::Duration;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

let ingress = Ranvier::http::<()>()
    .get("/status", status_circuit)
    .fallback_service(ServeDir::new("dist"))
    .timeout_layer(Duration::from_secs(30))
    .layer(PropagateRequestIdLayer::x_request_id())
    .layer(RequestBodyLimitLayer::new(1024 * 1024))
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid));
```

- **`TraceLayer::new_for_http()` logs at `DEBUG`.** For an access log at `INFO`, set the level with
  `make_span_with(DefaultMakeSpan::new().level(Level::INFO))` and `on_response(DefaultOnResponse::new().level(Level::INFO))`.
- **`timeout_layer` is Ranvier's own.** It cancels cooperatively, so a workflow stopped by the limit still reports how
  far it got (`408`, or `409` when an effect is unconfirmed). `tower_http::timeout::TimeoutLayer` drops the running
  circuit without that report; use it only as an outer limit that is longer.
- **Values from a layer:** `bus_from_extension::<T>()` copies the request extension `T` to the Bus of every route.
  `RequestId` is always on the Bus: the `x-request-id` header, or a new UUID. `PeerAddr`, the address of the other end
  of the connection, is a request extension: `bus_from_extension::<PeerAddr>()`.
- **Order inside a route:** guards run before the body is read and parsed, so an unauthenticated request with a broken
  body gets `401`.

## Examples

- [`hello-world`](../examples/hello-world/) — HTTP ingress baseline
- [`large_api_demo`](examples/large_api_demo.rs) — grouped-route guard visibility + `route_descriptors()` proof

## Route / Guard Introspection

`route_descriptors()` exports the effective guard stack for each route in
execution order. This keeps guard visibility explicit even when routes are
grouped or additional per-route guards are attached.

<!-- docs-snippet
use ranvier_http::prelude::*;
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
@@block@@
}
-->

```rust
let ingress = Ranvier::http::<()>()
    .guard(AuthGuard::<()>::bearer(vec!["token".into()]))
    .group("/api", |g| {
        g.guard(IdempotencyGuard::<()>::ttl_5min())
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
| iam.missing_token, iam.verification_failed | 401 |
| iam.policy_denied | 403 |
| iam.context_clear_failed, iam.context_write_denied, iam.verifier_panicked | 500 |

Responses contain fixed `kind: iam`, `event_type` and `error` fields; arbitrary
failure payloads are discarded. IAM failures use `Cache-Control: no-store`; `401`
adds `WWW-Authenticate: Bearer`. Other `Emit` labels retain `202` and their application
payloads, including unrelated iam-prefixed events. Durability rejection is checked
before domain mapping. with_response_mapper replaces this behavior; custom mappers
must define appropriate authentication scheme, denial and infrastructure status
handling. A verifier panic is an infrastructure failure, not invalid credentials
or permission to retry a possibly poisoned verifier. Runtime panic-hook privacy,
issuer/audience, tenant membership and production key/revocation policy remain
separate responsibilities.

High-level ordinary Axon ingress applies the same reserved IAM failures before
route-specific response mapping, including typed JSON and fallback responses.
Durability and cancellation rejection still take precedence. StreamingAxon uses
a separate execution path without the ordinary Axon IAM handle; configure its
explicit ingress guards and validate that authentication boundary separately.
Custom response extractors/transforms and response mappers remain application
policy and require their own audit.
