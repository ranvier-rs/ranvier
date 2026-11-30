// Generated from docs/03_guides/cookbook_outcome_from_result_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_outcome_from_result_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::PgPool;
#[derive(sqlx::FromRow)] struct User { id: String }
async fn _example(pool: PgPool) {
use ranvier_core::prelude::*;

// E: Display인 모든 Result<T, E>
let result: Result<Vec<User>, sqlx::Error> = sqlx::query_as("SELECT * FROM users")
    .fetch_all(&pool).await;

let outcome: Outcome<Vec<User>, String> = Outcome::from_result(result);
// Ok(users)  → Outcome::Next(users)
// Err(e)     → Outcome::Fault(e.to_string())
}
}

// docs/03_guides/cookbook_outcome_from_result_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
#[derive(sqlx::FromRow)] struct Department { id: String }
async fn _example(pool: PgPool) {
let outcome: Outcome<Vec<Department>, String> = Outcome::from_result_ctx(
    sqlx::query_as("SELECT * FROM departments")
        .fetch_all(&pool).await,
    "dept query failed"
);
// Err(e) → Outcome::Fault("dept query failed: <에러 메시지>")
}
}

// docs/03_guides/cookbook_outcome_from_result_ko.md block 03: same code as docs/03_guides/cookbook_outcome_from_result.md block 03

// docs/03_guides/cookbook_outcome_from_result_ko.md block 04: same code as docs/03_guides/cookbook_outcome_from_result.md block 04
