// Generated from docs/03_guides/deployment.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/deployment.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn serve(hello_axon: ranvier::Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

#[transition]
async fn health_check(
    _state: (),
    _resources: &(),
    _bus: &mut Bus,
) -> Outcome<String, String> {
    Outcome::Next(r#"{"status":"ok"}"#.to_string())
}

// Mount in your Axon setup
let health = Axon::simple::<String>("health")
    .then(health_check);

Ranvier::http()
    .bind("0.0.0.0:3000")
    .route("/health", health)
    .route("/api/hello", hello_axon)
    .run(())
    .await?;
Ok(())
}
}
