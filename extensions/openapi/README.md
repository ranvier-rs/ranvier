# Ranvier OpenAPI (`ranvier-openapi`)

Builds an OpenAPI 3.1 document from the routes of a `ranvier-http` ingress. From that document, the usual tools make
the TypeScript types and Zod schemas of the frontend, so a Rust type is written once.

```text
Rust types and routes -> openapi.json (committed) -> TypeScript types, Zod schemas, client functions
```

The document says only what the routes themselves say. There is no second place to describe an operation, so the
document cannot drift from the code.

| Part of the document | Comes from |
|---|---|
| method, path | the route |
| request body | `post_typed*`, `put_typed*`, `patch_typed*`, `*_validated_json_out`, `post_sse_typed` |
| `200` response | `*_json_out` |
| query, path parameters | `RouteSpec::query::<T>()`, `RouteSpec::path_params::<T>()`; the request is decoded with the same type |
| security | the guards of the route, with the schemes defined on the generator |
| operation id | method and path, or `RouteSpec::id` |
| summary, description, tags, other responses | `RouteSpec` |

## Usage

<!-- docs-snippet
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct User { id: u32 }
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateUser { name: String }
#[derive(serde::Deserialize, schemars::JsonSchema)]
struct ListUsers { role: Option<String> }
fn _example(
    list_users: ranvier_runtime::Axon<(), Vec<User>, String>,
    create_user: ranvier_runtime::Axon<CreateUser, User, String>,
) -> Result<(), Box<dyn std::error::Error>> {
@@block@@
    Ok(())
}
-->

```rust
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_openapi::prelude::*;

let ingress = Ranvier::http::<()>()
    .get_json_out(
        RouteSpec::new("/users").query::<ListUsers>().id("listUsers"),
        list_users,
    )
    .post_typed_json_out("/users", create_user);

let document = OpenApiGenerator::from_ingress(&ingress)
    .title("Users API")
    .version("1.0.0")
    .with_framework_errors()
    .build()?;
document.write_file("openapi.json")?;
```

[`examples/users_api.rs`](examples/users_api.rs) is a complete API with its document next to it.

## Keep the file current

Commit the document and compare it in a test. A change of the API then shows up in review, and a frontend is never
generated from an old contract. `check_file` names the places that differ and ignores formatting and line ends.

<!-- docs-snippet
fn document() -> ranvier_openapi::OpenApiDocument { unimplemented!() }
@@block@@
-->

```rust
#[test]
fn openapi_file_is_current() {
    let document = document();
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file("openapi.json").unwrap();
    }
    document.check_file("openapi.json").unwrap();
}
```

## Generate the frontend

Any OpenAPI 3.1 generator works. These two are known to:

| Tool | Gives |
|---|---|
| [`orval`](https://orval.dev) 8 | types, one function per operation, Zod schemas (`client: 'zod'`) |
| [`openapi-typescript`](https://openapi-ts.dev) 7 | types only |

```js
// orval.config.mjs
export default {
  api: { input: './openapi.json', output: { target: 'src/api/client.ts', client: 'fetch' } },
  zod: { input: './openapi.json', output: { target: 'src/api/zod.ts', client: 'zod' } },
}
```

In CI, run the Rust test above, generate, and fail if `git diff --exit-code` finds a change; then run the type check of
the frontend. Code that no longer fits the API fails there.

JavaScript without TypeScript gets the most from the Zod schemas, which check real answers at run time. Orval writes
the inner levels of a recursive type as `unknown` there; its TypeScript types are complete.

## What is an error

`build()` fails instead of writing a document that would mislead a client, and lists everything it found:

- **Two types with one name.** Name them with `#[schemars(rename = "...")]`. The name of a generic type does not have
  its parameters unless it asks for them: `#[schemars(rename = "{T}Page")]`.
- **Operations a client cannot tell apart:** a repeated operation id or route, or paths that differ only in the names
  of their parameters.
- **A path type that does not name the parameters of its path,** or a query type with a field that is not a primitive,
  an enum or a list of them.
- **A guard that names a security scheme the document does not define.** `with_bearer_auth()`, `with_cookie_auth(name)`
  and `with_security_scheme(name, scheme)` define them.

## What the types look like

- A type can differ between requests and responses: a field with a serde default, or an `Option`, may be left out of a
  request but is always in a response. Such a type is `User` in responses and `UserInput` in requests.
- Limits come from `#[schemars(length(min = 2))]` and the like, and from `#[validate(...)]` attributes of the same
  form. A check that JSON Schema cannot express stays on the server.
- JavaScript reads integers above 2^53 inexactly. Send a large `i64` or `u64` as a string.
- Types of other crates need the matching `schemars` feature (`uuid1`, `chrono04`, `rust_decimal1`), or
  `#[schemars(with = "String")]` on the field.
- `get`, `post` and the other routes with an `IntoResponse` output do not know their body. Use `*_json_out`, or declare
  it with `RouteSpec::response`.
- Health endpoints, system routes and routes marked `RouteSpec::internal()` are left out.

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
