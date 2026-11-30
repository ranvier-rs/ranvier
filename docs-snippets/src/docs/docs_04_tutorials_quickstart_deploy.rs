// Generated from docs/04_tutorials/quickstart_deploy.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/quickstart_deploy.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;

#[derive(Clone)]
struct HealthCheck;

#[async_trait::async_trait]
impl Transition<(), String> for HealthCheck {
    type Error = Never;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, Never> {
        Outcome::next(r#"{"status":"ok","service":"my-app"}"#.to_string())
    }
}

// In main():
// .route("/health", Axon::<(), (), Never>::new("health").then(HealthCheck))
}
