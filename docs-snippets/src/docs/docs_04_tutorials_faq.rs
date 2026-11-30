// Generated from docs/04_tutorials/faq.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/faq.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_macros::transition;
}

// docs/04_tutorials/faq.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() -> HttpIngress<()> {
Ranvier::http().bind("127.0.0.1:3001")
}
}

// docs/04_tutorials/faq.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), sqlx::Error> {
// PostgreSQL pool with limits
let pool = sqlx::postgres::PgPoolOptions::new()
    .max_connections(20)        // ← limit concurrent DB connections
    .min_connections(2)
    .connect_with(
        sqlx::postgres::PgConnectOptions::new()
            .host("localhost")
            .database("mydb"),
    )
    .await?;
Ok(())
}
}

// docs/04_tutorials/faq.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// ❌ Old (0.11)
use ranvier_http::ingress::RouteGroup;

// ✅ New (0.12) — already in prelude
use ranvier_http::prelude::*;
}
