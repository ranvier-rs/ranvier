// Generated from docs/manual/01_CORE_CONCEPTS.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/01_CORE_CONCEPTS.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
#[derive(serde::Serialize, serde::Deserialize)]
struct Order;
macro_rules! step {
    ($name:ident) => {
        #[derive(Clone)]
        struct $name;
        #[async_trait::async_trait]
        impl Transition<Order, Order> for $name {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: Order, _resources: &(), _bus: &mut Bus) -> Outcome<Order, String> {
                Outcome::Next(input)
            }
        }
    };
}
step!(ValidateUser);
step!(ChargePayment);
step!(ShipItem);
fn _example() {
let axon = Axon::new("OrderProcess")
    .then(ValidateUser)
    .then(ChargePayment)
    .then(ShipItem);
}
}

// docs/manual/01_CORE_CONCEPTS.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Default)]
struct AppConfig;
struct DbPool;
impl DbPool {
    fn new() -> Self {
        DbPool
    }
}
fn _example() {
let mut bus = ranvier_core::ranvier_bus!(
    AppConfig::default(),
    DbPool::new(),
);
}
}

// docs/manual/01_CORE_CONCEPTS.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use std::convert::Infallible;
struct MyLogic;

#[async_trait]
impl Transition<String, i32> for MyLogic {
    type Error = Infallible;
    type Resources = ();

    async fn run(
        &self,
        input: String,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<i32, Self::Error> {
        Outcome::Next(input.len() as i32)
    }
}
}
