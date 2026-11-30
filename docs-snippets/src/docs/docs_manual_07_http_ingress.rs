// Generated from docs/manual/07_HTTP_INGRESS.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/07_HTTP_INGRESS.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example(
    hello_axon: Axon<(), String, String, ()>,
    user_axon: Axon<(), String, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("0.0.0.0:3000")
    .get("/", hello_axon)
    .group("/api/v1", |v1| {
        v1.get_json_out("/users", user_axon)
    })
    .run(()).await?;
Ok(())
}
}

// docs/manual/07_HTTP_INGRESS.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(my_axon: Axon<(), String, String, ()>) {
let ingress = Ranvier::http::<()>()
    .guard(CorsGuard::<()>::permissive())
    .route("/data", my_axon);
}
}
