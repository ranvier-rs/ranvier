// Generated from docs/02_api_spec/api_spec.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/02_api_spec/api_spec.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[ranvier::transition]
async fn MyTransition() -> ranvier::core::outcome::Outcome<(), String> {
    ranvier::core::outcome::Outcome::Next(())
}
fn _example() {
use ranvier::prelude::*;

let axon = Axon::<(), (), String>::new("Hello")
    .then(MyTransition);
}
}

// docs/02_api_spec/api_spec.md block 03: same code as docs/01_architecture/core_framework.md block 02

// docs/02_api_spec/api_spec.md block 07
#[rustfmt::skip]
mod b07 {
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
fn _example() {
let axon = Axon::<(), (), String>::new("Hello")
    .then(StepA)
    .then(StepB);
}
}

// docs/02_api_spec/api_spec.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example(axon: Axon<(), (), String>) {
let mut bus = Bus::new();
let outcome = axon.execute((), &(), &mut bus).await;
}
}

// docs/02_api_spec/api_spec.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example(
    hello_axon: Axon<(), String, String>,
    not_found_axon: Axon<(), String, String>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("127.0.0.1:3000")
    .route("/", hello_axon)
    .fallback(not_found_axon)
    .run(())
    .await?;
Ok(())
}
}

// docs/02_api_spec/api_spec.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;

#[derive(Clone)]
struct AddOne;

#[async_trait]
impl Transition<i32, i32> for AddOne {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        state: i32,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<i32, Self::Error> {
        Outcome::Next(state + 1)
    }
}
}

// docs/02_api_spec/api_spec.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(axon: Axon<(), (), String>) -> anyhow::Result<()> {
let json = serde_json::to_string_pretty(axon.schematic())?;
Ok(())
}
}
