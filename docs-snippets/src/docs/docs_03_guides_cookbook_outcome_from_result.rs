// Generated from docs/03_guides/cookbook_outcome_from_result.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_outcome_from_result.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use sqlx::PgPool;
#[derive(sqlx::FromRow)] struct User { id: String }
async fn _example(pool: PgPool) {
use ranvier_core::prelude::*;

// Any Result<T, E> where E: Display
let result: Result<Vec<User>, sqlx::Error> = sqlx::query_as("SELECT * FROM users")
    .fetch_all(&pool).await;

let outcome: Outcome<Vec<User>, String> = Outcome::from_result(result);
// Ok(users)  → Outcome::Next(users)
// Err(e)     → Outcome::Fault(e.to_string())
}
}

// docs/03_guides/cookbook_outcome_from_result.md block 02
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
// Err(e) → Outcome::Fault("dept query failed: <error message>")
}
}

// docs/03_guides/cookbook_outcome_from_result.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
#[derive(Clone, Serialize, Deserialize, sqlx::FromRow)] struct Department { id: String }
#[transition]
async fn get_dept(_: (), _: &(), bus: &mut Bus) -> Outcome<Department, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool");
    let id: String = try_outcome!(bus.path_param("id"), "path param");

    let dept = try_outcome!(
        sqlx::query_as("SELECT * FROM departments WHERE id = $1")
            .bind(&id)
            .fetch_optional(&pool).await,
        "dept query"
    );

    match dept {
        Some(d) => Outcome::Next(d),
        None => Outcome::Fault(format!("Department {id} not found")),
    }
}
}

// docs/03_guides/cookbook_outcome_from_result.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Deserialize)] struct Config {}
async fn _example(raw: String) {
// serde_json
let data = Outcome::from_result_ctx(
    serde_json::from_str::<Config>(&raw),
    "JSON parse"
);

// std::io
let content = Outcome::from_result_ctx(
    std::fs::read_to_string("config.toml"),
    "file read"
);

// reqwest
let response = Outcome::from_result_ctx(
    reqwest::get("https://api.example.com/data").await,
    "HTTP call"
);
}
}
