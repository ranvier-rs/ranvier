// Generated from ranvier/http/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/http/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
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
Ok(())
}
}

// ranvier/http/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
#[derive(Clone)]
struct AppState;
let create_user_circuit: Axon<CreateUser, String, String, AppState> = todo!();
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
}
}

// ranvier/http/README.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_guard::prelude::*;
use ranvier_http::prelude::*;
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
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
}
}
