// Generated from ranvier/extensions/openapi/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/extensions/openapi/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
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
    Ok(())
}
}

// ranvier/extensions/openapi/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn document() -> ranvier_openapi::OpenApiDocument { unimplemented!() }
#[test] #[ignore = "docs-snippets: compile-only"]
fn openapi_file_is_current() {
    let document = document();
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file("openapi.json").unwrap();
    }
    document.check_file("openapi.json").unwrap();
}
}
