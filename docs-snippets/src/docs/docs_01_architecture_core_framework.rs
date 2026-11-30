// Generated from docs/01_architecture/core_framework.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/01_architecture/core_framework.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
#[async_trait]
pub trait Transition<From, To> {
    type Error;
    type Resources;
    async fn run(
        &self,
        state: From,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<To, Self::Error>;
}
}

// docs/01_architecture/core_framework.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
pub enum Outcome<T, E> {
    Next(T),
    Branch(String, Option<serde_json::Value>),
    Jump(uuid::Uuid, Option<serde_json::Value>),
    Emit(String, Option<serde_json::Value>),
    Fault(E),
}
}

// docs/01_architecture/core_framework.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn StepA() -> Outcome<(), String> {
    Outcome::Next(())
}
#[transition]
async fn StepB() -> Outcome<(), String> {
    Outcome::Next(())
}
async fn _example() {
let axon = Axon::<(), (), String>::new("Hello")
    .then(StepA)
    .then(StepB);

let mut bus = Bus::new();
let outcome = axon.execute((), &(), &mut bus).await;
}
}
