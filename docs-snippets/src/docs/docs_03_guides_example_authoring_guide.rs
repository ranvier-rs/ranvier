// Generated from docs/03_guides/example_authoring_guide.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/example_authoring_guide.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
//! Example Name
//!
//! ## Purpose
//! One-sentence description of what this example demonstrates.
//!
//! ## Run
//! ```bash
//! cargo run -p my-new-example
//! ```
//!
//! ## Key Concepts
//! - Concept 1
//! - Concept 2
//!
//! ## Prerequisites
//! - `hello-world` — basic Transition + Axon usage
//!
//! ## Next Steps
//! - `another-example` — related pattern
}

// docs/03_guides/example_authoring_guide.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
struct Input;
struct Output;
#[derive(Clone)]
struct MyStep;

#[async_trait]
impl Transition<Input, Output> for MyStep {
    type Error = String;       // or custom error type
    type Resources = ();       // or custom resource type

    async fn run(
        &self,
        input: Input,
        resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<Output, Self::Error> {
        let output = todo!("compute Output from input");
        Outcome::Next(output)
    }
}
}

// docs/03_guides/example_authoring_guide.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Input;
#[derive(Clone)]
struct Step1;
#[derive(Clone)]
struct Step2;
#[async_trait::async_trait]
impl Transition<Input, Input> for Step1 {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Input, String> {
        Outcome::Next(input)
    }
}
#[async_trait::async_trait]
impl Transition<Input, Input> for Step2 {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Input, String> {
        Outcome::Next(input)
    }
}
fn build() {
// Correct
let axon = Axon::<Input, Input, String, ()>::new("label")
    .then(Step1)
    .then(Step2);

// Also correct (Resources defaults to ())
let axon = Axon::<Input, Input, String>::new("label")
    .then(Step1);
}
}

// docs/03_guides/example_authoring_guide.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
// Both matches below read the same `result`, so it is a const here.
#[allow(non_upper_case_globals)]
const result: Outcome<String, String> = Outcome::Next(String::new());
fn check(expected: String) {
// In main functions — use _ => {}
match result {
    Outcome::Next(val) => println!("Success: {:?}", val),
    Outcome::Fault(e) => println!("Error: {}", e),
    _ => {}
}

// In tests — use other => panic!
match result {
    Outcome::Next(val) => assert_eq!(val, expected),
    other => panic!("Expected Next, got: {:?}", other),
}
}
}

// docs/03_guides/example_authoring_guide.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;                    // or SimpleAxon, etc.
use serde::{Deserialize, Serialize};
// ... other imports
}
