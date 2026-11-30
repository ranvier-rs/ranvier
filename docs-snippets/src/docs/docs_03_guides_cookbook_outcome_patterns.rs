// Generated from docs/03_guides/cookbook_outcome_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_outcome_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::Bus;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> ranvier::prelude::Outcome<(), String> {
use ranvier_core::{prelude::*, try_outcome};

let pool = try_outcome!(bus.get_cloned::<PgPool>());
// On Err: returns Outcome::Fault(e.to_string())
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> Outcome<(), String> {
let pool = try_outcome!(bus.get_cloned::<PgPool>(), "PgPool not in Bus");
// On Err: returns Outcome::Fault("PgPool not in Bus: <error>")
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use sqlx::PgPool;
fn _example(bus: &mut Bus) -> Outcome<(), String> {
// BEFORE (v0.41): manual match
let pool = match bus.get_cloned::<PgPool>() {
    Ok(p) => p,
    Err(e) => return Outcome::Fault(e.to_string()),
};

// AFTER (v0.42+): try_outcome!
let pool = try_outcome!(bus.get_cloned::<PgPool>());
todo!()
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
let outcome: Outcome<i64, String> = Outcome::from_result("42".parse::<i64>());
// Ok(42) → Outcome::Next(42)
// Err(e) → Outcome::Fault(e.to_string())
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
let result = Outcome::<i64, String>::Next(10)
    .and_then(|n| {
        if n > 0 {
            Outcome::Next(n * 2)
        } else {
            Outcome::Fault("must be positive".into())
        }
    })
    .and_then(|n| Outcome::Next(format!("result = {n}")));
// Next("result = 20")
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
// map: transform Next value
let doubled = Outcome::<i64, String>::Next(5).map(|n| n * n);
// Next(25)

// map_fault: transform Fault value (error type conversion)
let typed_err = Outcome::<(), i32>::Fault(404)
    .map_fault(|code| format!("HTTP {code}"));
// Fault("HTTP 404")
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(some_outcome: Outcome<i64, String>) {
let value = some_outcome.unwrap_or(0);
// Next(42) → 42
// Fault(_) / Branch(_) / Jump(_) / Emit(_) → 0
}
}

// docs/03_guides/cookbook_outcome_patterns.md block 08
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
    let pool = try_outcome!(bus.get_cloned::<PgPool>(), "DB unavailable");

    Outcome::from_result(
        sqlx::query_as("SELECT * FROM orders WHERE id = $1")
            .bind(input.order_id)
            .fetch_one(&pool)
            .await
            .map_err(|e| e.to_string())
    )
    .and_then(|order: Order| {
        if order.status == "cancelled" {
            Outcome::Fault("Order already cancelled".into())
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
