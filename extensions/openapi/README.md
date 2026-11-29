# Ranvier OpenAPI (`ranvier-openapi`)

OpenAPI 3.0 generation helpers for `ranvier-http`.

## Key Components

| Component | Purpose |
|---|---|
| `OpenApiGenerator::from_ingress()` | Builds an OpenAPI document from `HttpIngress::route_descriptors()` |
| `OpenApiDocument` | Serializable OpenAPI 3.0 spec |
| `swagger_ui_html()` | Generates Swagger UI HTML for embedded docs |

## Usage

<!-- docs-snippet
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateUser { name: String }
fn _example(
    get_user: ranvier_runtime::Axon<(), String, String>,
    create_user: ranvier_runtime::Axon<CreateUser, String, String>,
) {
@@block@@
}
-->

```rust
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_openapi::prelude::*;

let ingress = Ranvier::http::<()>()
    .get("/users/:id", get_user)
    .post_typed("/users", create_user)
    .health_endpoint("/healthz");

let openapi = OpenApiGenerator::from_ingress(&ingress)
    .title("Users API")
    .version("0.1.0")
    .with_bearer_auth()
    .with_problem_detail_errors()
    .summary(http::Method::GET, "/users/:id", "Get a user by id")
    .build_json();
```

## Automatic Inference Boundary

`ranvier-openapi` can infer the following directly from ingress descriptors:

- HTTP method and normalized path
- path parameters
- typed request body schema from `post_typed` / `put_typed` / `patch_typed`
  and the opt-in validated JSON-out variants
- health/readiness/liveness routes exported by `HttpIngress`
- explicit `AuthGuard` hints carried by route descriptors when `with_bearer_auth()` is enabled

`ranvier-openapi` does **not** infer the following automatically:

- domain-specific error mappings that live outside OpenAPI-bearing examples
- transition output schemas unless the caller patches them
- security requirements for routes that do not expose explicit guard metadata
- API key/custom auth strategies carried by `AuthGuard` unless the caller adds
  explicit OpenAPI patches for them
- arbitrary response headers or policy behavior outside the descriptor surface

Use manual patches such as `summary()`, `json_request_schema()`,
`json_response_schema()`, `with_bearer_auth()`, and
`with_problem_detail_errors()` when the runtime surface needs more explicit
documentation than the ingress descriptors alone can provide.

## DTO Constraints, Orval, and Zod

Validated JSON routes in `ranvier-http` use `validator::Validate` at runtime and
still expose the same `schemars::JsonSchema` request body metadata through
`route_descriptors()`. A practical DTO pattern is:

```rust
#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema, validator::Validate)]
struct CreateUser {
    #[validate(length(min = 3, max = 32))]
    #[schemars(length(min = 3, max = 32), regex(pattern = "^[a-z][a-z0-9_]+$"))]
    username: String,

    #[validate(email)]
    #[schemars(email)]
    email: String,
}
```

The generated OpenAPI schema is the contract surface for frontend generators
such as Orval or Zod. Ranvier does not own those generated frontend artifacts.
When a validator is custom, cross-field, or otherwise not representable in JSON
Schema, treat it as server-enforced behavior and document the limit explicitly
for clients.

## Examples

- [`openapi-demo`](../../examples/openapi-demo/) — primary generator/spec parity example
- [`admin-crud-demo`](../../examples/admin-crud-demo/) — authenticated OpenAPI/docs sanity reference

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
