// Generated from docs/03_guides/manual_http.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/manual_http.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn serve(
    hello_axon: Axon<(), String, String>,
    user_axon: Axon<(), String, String>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
  .bind("0.0.0.0:3000")
  .get("/", hello_axon)
  .group("/api/v1", |v1| {
      v1.get("/users", user_axon)
  })
  .run(()).await?;
Ok(())
}
}
