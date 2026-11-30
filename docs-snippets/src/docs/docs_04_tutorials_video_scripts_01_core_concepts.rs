// Generated from docs/04_tutorials/video_scripts/01_core_concepts.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/video_scripts/01_core_concepts.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn greet(_input: (), _resources: &(), _bus: &mut Bus)
    -> Outcome<String, String>
{
    Outcome::Next("Hello!".to_string())
}
}

// docs/04_tutorials/video_scripts/01_core_concepts.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
enum Outcome<T, E> {
    Next(T),                                    // continue the pipeline
    Branch(String, Option<serde_json::Value>),  // take a named branch
    Jump(uuid::Uuid, Option<serde_json::Value>), // jump to another node
    Emit(String, Option<serde_json::Value>),    // emit a side-effect event
    Fault(E),                                   // surface an error
}
}

// docs/04_tutorials/video_scripts/01_core_concepts.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn greet() -> Outcome<String, String> {
    todo!()
}
fn _example() {
let greet_axon = Axon::<(), (), String>::new("greet")
    .then(greet);
}
}

// docs/04_tutorials/video_scripts/01_core_concepts.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn validate_input() -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn charge_payment() -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn create_order() -> Outcome<(), String> {
    todo!()
}
#[transition]
async fn send_confirmation() -> Outcome<(), String> {
    todo!()
}
fn _example() {
let pipeline = Axon::<(), (), String>::new("order")
    .then(validate_input)
    .then(charge_payment)
    .then(create_order)
    .then(send_confirmation);
}
}

// docs/04_tutorials/video_scripts/01_core_concepts.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn set_trace_id(input: (), _: &(), bus: &mut Bus)
    -> Outcome<(), String>
{
    bus.insert("trace-123".to_string());  // write
    Outcome::Next(())
}

#[transition]
async fn use_trace_id(input: (), _: &(), bus: &mut Bus)
    -> Outcome<String, String>
{
    let id = bus.get_cloned::<String>().unwrap_or_default();
    Outcome::Next(format!("processed with trace={}", id))  // read
}
}

// docs/04_tutorials/video_scripts/01_core_concepts.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example(greet_axon: Axon<(), String, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("127.0.0.1:3000")
    .route("/", greet_axon)
    .run(())
    .await?;
Ok(())
}
}
