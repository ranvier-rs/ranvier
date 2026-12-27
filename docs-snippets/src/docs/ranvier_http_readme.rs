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
use ranvier_http::prelude::*;
use schemars::JsonSchema;
use serde::Deserialize;
fn _example(find_order: ranvier_runtime::Axon<(), String, String>) {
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
let _ = ingress;
}
}

// ranvier/http/README.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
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
let _ = ingress;
}
}

// ranvier/http/README.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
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
let _ = ingress;
}
}

// ranvier/http/README.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
fn _example(status_circuit: ranvier_runtime::Axon<(), String, String>) {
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
}
}
