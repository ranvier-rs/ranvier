// Generated from docs/03_guides/cookbook_json_outcomes_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_json_outcomes_ko.md block 01: same code as docs/03_guides/cookbook_json_outcomes.md block 01

// docs/03_guides/cookbook_json_outcomes_ko.md block 02: same code as docs/03_guides/cookbook_json_outcomes.md block 02

// docs/03_guides/cookbook_json_outcomes_ko.md block 03: same code as docs/03_guides/cookbook_json_outcomes.md block 03

// docs/03_guides/cookbook_json_outcomes_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use uuid::Uuid;
fn _example(bus: &Bus) -> Result<(), String> {
use ranvier_http::BusHttpExt;  // 또는 prelude를 통해

// Path 파라미터: /api/items/:id
let id: Uuid = bus.path_param("id")?;  // Result<T: FromStr, String>

// Query 파라미터: /api/items?page=2
let page: Option<i64> = bus.query_param("page");  // Option<T: FromStr>

// 기본값이 있는 Query: /api/items?per_page=10
let per_page: i64 = bus.query_param_or("per_page", 10);  // T: FromStr
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes_ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) -> Outcome<(), String> {
// BEFORE (v0.42): 수동 PathParams 추출
let id: u64 = match bus.read::<PathParams>().and_then(|p| p.get("id")) {
    Some(raw) => match raw.parse() {
        Ok(id) => id,
        Err(_) => return Outcome::Fault("유효하지 않은 ID".into()),
    },
    None => return Outcome::Fault("ID 누락".into()),
};

// AFTER (v0.43): BusHttpExt::path_param()
let id: u64 = match bus.path_param("id") {
    Ok(id) => id,
    Err(e) => return Outcome::Fault(e),
};
Outcome::next(())
}
}

// docs/03_guides/cookbook_json_outcomes_ko.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Result<(), String> {
// BEFORE: read()는 Option<&T> 반환, .cloned() 필요
let pool = bus.read::<PgPool>().cloned()
    .ok_or_else(|| "PgPool이 Bus에 없음")?;
Ok(())
}
}

// docs/03_guides/cookbook_json_outcomes_ko.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use sqlx::PgPool;
fn _example(bus: &Bus) -> Outcome<(), String> {
// AFTER: get_cloned()는 Result<T, BusAccessError> 반환
let pool = bus.get_cloned::<PgPool>().expect("PgPool");

// Outcome 컨텍스트에서 try_outcome!과 함께:
let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool이 Bus에 없음");
Outcome::next(())
}
}

// docs/03_guides/cookbook_json_outcomes_ko.md block 08: same code as docs/03_guides/cookbook_json_outcomes.md block 08

// docs/03_guides/cookbook_json_outcomes_ko.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(outcome: Outcome<serde_json::Value, String>) {
use ranvier_http::outcome_to_json_response;

let response: HttpResponse = outcome_to_json_response(outcome);
// Next(T) → 200 OK JSON
// Fault(E) → 500 디버그 메시지
}
}
