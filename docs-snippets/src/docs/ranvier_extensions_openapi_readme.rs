// Generated from ranvier/extensions/openapi/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/extensions/openapi/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateUser { name: String }
fn _example(
    get_user: ranvier_runtime::Axon<(), String, String>,
    create_user: ranvier_runtime::Axon<CreateUser, String, String>,
) {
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
}
}

// ranvier/extensions/openapi/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema, validator::Validate)]
struct CreateUser {
    #[validate(length(min = 3, max = 32))]
    #[schemars(length(min = 3, max = 32), regex(pattern = "^[a-z][a-z0-9_]+$"))]
    username: String,

    #[validate(email)]
    #[schemars(email)]
    email: String,
}
}
