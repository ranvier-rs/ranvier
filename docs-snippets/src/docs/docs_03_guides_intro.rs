// Generated from docs/03_guides/intro.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/intro.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Clone)]
struct Hello;
#[async_trait::async_trait]
impl ranvier::Transition<(), String> for Hello {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut ranvier::Bus) -> ranvier::Outcome<String, String> {
        ranvier::Outcome::Next("Hello, Ranvier!".into())
    }
}
async fn serve() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("Hello")
    .then(Hello);

Ranvier::http()
    .bind("127.0.0.1:3000")
    .route("/", axon)
    .run(())
    .await?;
Ok(())
}
}
