// Generated from ranvier/docs/MIGRATION.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/docs/MIGRATION.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example(ingress: ranvier_http::HttpIngress<()>) {
use tower_http::services::{ServeDir, ServeFile};

let ingress = ingress.fallback_service(ServeDir::new("dist").fallback(ServeFile::new("dist/index.html")));
let _ = ingress;
}
}

// ranvier/docs/MIGRATION.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
use ranvier_runtime::prelude::*;

// Before: explicit generics
let axon: Axon<String, String, String> = Axon::new("Demo");

// After: SimpleAxon (Error = String)
let axon: SimpleAxon<String, String> = Axon::new("Demo");

// Or: TypedAxon (Error = RanvierError)
let axon: TypedAxon<String, String> = Axon::new("Demo");

// Or: InfallibleAxon (Error = ranvier_core::Never) — for infallible pipelines
let axon: InfallibleAxon<String, String> = Axon::new("Demo");
}
}

// ranvier/docs/MIGRATION.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct Input { name: String }
struct Output { name: String }
struct MyNode;
use ranvier_core::prelude::*; // RanvierError now included

#[async_trait::async_trait]
impl Transition<Input, Output> for MyNode {
    type Error = RanvierError; // instead of String
    type Resources = ();

    async fn run(&self, input: Input, _: &(), _: &mut Bus) -> Outcome<Output, RanvierError> {
        if input.name.is_empty() {
            return Outcome::Fault(RanvierError::validation("input is invalid"));
        }
        Outcome::Next(Output { name: input.name })
    }
}
}

// ranvier/docs/MIGRATION.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::Outcome;
fn _example() -> ranvier_core::Outcome<ranvier_http::Html, String> {
use ranvier_http::Html;
// Returns text/html; charset=utf-8
Outcome::Next(Html("<h1>Hello</h1>".to_string()))
}
}

// ranvier/docs/MIGRATION.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
fn _example(
    ingress: HttpIngress<()>,
    create_axon: ranvier_runtime::Axon<(), String, String>,
    error_mapper: fn(&String) -> HttpResponse,
) -> HttpIngress<()> {
ingress
// New: post_with_error, put_with_error, delete_with_error, patch_with_error
.post_with_error("/items", create_axon, error_mapper)
}
}

// ranvier/docs/MIGRATION.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
// After: implement the StaticAxon trait
use ranvier_core::{Bus, Outcome, StaticAxon};

struct LandingPage;

impl StaticAxon for LandingPage {
    type Output = String;
    type Error = anyhow::Error;

    fn name(&self) -> &'static str {
        "landing_page"
    }

    fn generate(&self, _bus: &mut Bus) -> anyhow::Result<Outcome<String, anyhow::Error>> {
        Ok(Outcome::Next("Welcome".to_string()))
    }
}
}

// ranvier/docs/MIGRATION.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(serde::Deserialize)]
struct MyConfig { name: String }
fn _example() -> anyhow::Result<()> {
// After
let content = std::fs::read_to_string("config.json")?;
let data: MyConfig = serde_json::from_str(&content)?;
Ok(())
}
}

// ranvier/docs/MIGRATION.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
fn _example() -> Axon<(), (), String, ()> {
// After
Axon::<(), (), String, ()>::new("MyFlow")
}
}

// ranvier/docs/MIGRATION.md block 15
#[rustfmt::skip]
mod b15 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
struct MyTransition;
// After
#[async_trait::async_trait]
impl Transition<(), String> for MyTransition {
    type Error = String;
    type Resources = ();

    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::next("result".to_string())
    }
}
}
