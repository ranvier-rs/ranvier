// Generated from docs/04_tutorials/video_scripts/02_first_api.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/video_scripts/02_first_api.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

// Add to resources struct:
#[derive(Clone)]
struct ApiResources {
    service_name: String,
    database_url: String,  // we'll use this later
}

// Add new transition:
#[transition]
async fn greet_user(
    _input: (),
    resources: &ApiResources,
) -> Outcome<String, String> {
    Outcome::Next(format!("Welcome to {}!", resources.service_name))
}

// Group the routes under /api (called from main()):
fn api_routes(
    app: HttpIngress<ApiResources>,
    greet_axon: Axon<(), String, String, ApiResources>,
) -> HttpIngress<ApiResources> {
    let greet_user_axon = Axon::<(), (), String, ApiResources>::new("greet-user").then(greet_user);
    app.group("/api", |api| {
        api.get("/hello", greet_axon)        // existing
            .get("/greet", greet_user_axon)  // new
    })
}
}

// docs/04_tutorials/video_scripts/02_first_api.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ApiResources { service_name: String }
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct GreetRequest {
    name: String,
}

#[transition]
async fn greet_by_name(
    req: GreetRequest,
    resources: &ApiResources,
) -> Outcome<String, String> {
    // `post_json` deserializes the HTTP JSON body into the transition input
    Outcome::Next(format!("Hello, {}! From {}", req.name, resources.service_name))
}

// Wire in main():
// .post_json("/api/greet", Axon::<GreetRequest, GreetRequest, String, ApiResources>::new("greet-by-name").then(greet_by_name))
}

// docs/04_tutorials/video_scripts/02_first_api.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ApiResources { service_name: String }
#[derive(serde::Serialize, serde::Deserialize)]
struct GreetRequest { name: String }
#[transition]
async fn greet_by_name(
    req: GreetRequest,
    resources: &ApiResources,
) -> Outcome<String, String> {
    // A missing or malformed body is rejected by `post_json` before this runs
    if req.name.is_empty() {
        return Outcome::Fault("name cannot be empty".to_string());
    }

    Outcome::Next(format!("Hello, {}! From {}", req.name, resources.service_name))
}
}
