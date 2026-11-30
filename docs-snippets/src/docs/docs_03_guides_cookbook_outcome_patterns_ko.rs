// Generated from docs/03_guides/cookbook_outcome_patterns_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_outcome_patterns_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::Bus;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> ranvier::prelude::Outcome<(), String> {
use ranvier_core::{prelude::*, try_outcome};

let pool = try_outcome!(bus.get_cloned::<PgPool>());
// Err 시: Outcome::Fault(e.to_string()) 반환
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> Outcome<(), String> {
let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool이 Bus에 없음");
// Err 시: Outcome::Fault("PgPool이 Bus에 없음: <에러>") 반환
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> Outcome<(), String> {
// BEFORE (v0.41): 수동 match
let pool = match bus.get_cloned::<PgPool>() {
    Ok(p) => p,
    Err(e) => return Outcome::Fault(e.to_string()),
};

// AFTER (v0.42+): try_outcome!
let pool = try_outcome!(bus.get_cloned::<PgPool>());
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns_ko.md block 04: same code as docs/03_guides/cookbook_outcome_patterns.md block 04

// docs/03_guides/cookbook_outcome_patterns_ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
let result = Outcome::<i64, String>::Next(10)
    .and_then(|n| {
        if n > 0 { Outcome::Next(n * 2) }
        else { Outcome::Fault("양수여야 합니다".into()) }
    })
    .and_then(|n| Outcome::Next(format!("결과 = {n}")));
// Next("결과 = 20")
}
}

// docs/03_guides/cookbook_outcome_patterns_ko.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
// map: Next 값 변환
let doubled = Outcome::<i64, String>::Next(5).map(|n| n * n);
// Next(25)

// map_fault: Fault 값 변환 (에러 타입 변환)
let typed_err = Outcome::<(), i32>::Fault(404)
    .map_fault(|code| format!("HTTP {code}"));
// Fault("HTTP 404")
}
}

// docs/03_guides/cookbook_outcome_patterns_ko.md block 07: same code as docs/03_guides/cookbook_outcome_patterns.md block 07

// docs/03_guides/cookbook_outcome_patterns_ko.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
struct OrderInput { order_id: i64 }
#[derive(sqlx::FromRow)] struct Order { id: i64, total: f64, status: String }
struct OrderResult { id: i64, total: f64, status: String }
struct ProcessOrder;
impl ProcessOrder {
async fn process_order(
    &self, input: OrderInput, _res: &(), bus: &mut Bus,
) -> Outcome<OrderResult, String> {
    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "DB 사용 불가");

    Outcome::from_result(
        sqlx::query_as("SELECT * FROM orders WHERE id = $1")
            .bind(input.order_id)
            .fetch_one(&pool)
            .await
            .map_err(|e| e.to_string())
    )
    .and_then(|order: Order| {
        if order.status == "cancelled" {
            Outcome::Fault("주문이 이미 취소됨".into())
        } else {
            Outcome::Next(order)
        }
    })
    .map(|order| OrderResult {
        id: order.id,
        total: order.total,
        status: order.status,
    })
}
}
}
