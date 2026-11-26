// Generated from vscode/snippets/rust.json and the Toolbox templates by vscode/scripts/extract-snippet-fixture.ts. Do not edit.
// rust.json/Ranvier Transition (input)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_0_rust_ranvier_transition_input {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(input: Input) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, ()>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (no parameters)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_1_rust_ranvier_transition_no_parameters {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name() -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, ()>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (input, resources)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_2_rust_ranvier_transition_input_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(input: Input, resources: &Resources) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (input, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_3_rust_ranvier_transition_input_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(input: Input, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, ()>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (input, resources, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_4_rust_ranvier_transition_input_resources_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(input: Input, resources: &Resources, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (resources)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_5_rust_ranvier_transition_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(resources: &Resources) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_6_rust_ranvier_transition_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, ()>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (resources, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_7_rust_ranvier_transition_resources_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition]
async fn step_name(resources: &Resources, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (input, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_8_rust_ranvier_transition_input_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition(resources = Resources)]
async fn step_name(input: Input) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (no parameters, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_9_rust_ranvier_transition_no_parameters_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition(resources = Resources)]
async fn step_name() -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (Bus, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_10_rust_ranvier_transition_bus_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition(resources = Resources)]
async fn step_name(bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (input, Bus, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_11_rust_ranvier_transition_input_bus_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
#[transition(resources = Resources)]
async fn step_name(input: Input, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// rust.json/Ranvier Transition (manual)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_12_rust_ranvier_transition_manual {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type InputType = String;
type OutputType = String;
#[derive(Clone)]
struct MyTransition;

#[async_trait::async_trait]
impl Transition<InputType, OutputType> for MyTransition {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: InputType,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<OutputType, String> {
        Outcome::Next(todo!())
    }
}
fn attach() {
    let _ = Axon::<InputType, InputType, String>::new("manual").then(MyTransition);
}
}

// rust.json/Ranvier Axon Builder
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_13_rust_ranvier_axon_builder {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
#[transition]
async fn first_transition(input: Input) -> Outcome<Input, String> {
    Outcome::Next(input)
}
#[transition]
async fn second_transition(input: Input) -> Outcome<Input, String> {
    Outcome::Next(input)
}
async fn snippet(input: Input) {
let axon = Axon::<Input, Input, String>::new("CircuitName")
    .then(first_transition)
    .then(second_transition);

let mut bus = Bus::new();
let result = axon.execute(input, &(), &mut bus).await;
let _ = result;
}
}

// rust.json/Ranvier Bus Insert/Get
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_14_rust_ranvier_bus_insert_get {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct ResourceType;
fn snippet(bus: &mut Bus, resource: ResourceType) {
// Insert a resource into the Bus
bus.insert(resource);

// Retrieve an owned clone from the Bus (v0.43)
let value = bus.get_cloned::<ResourceType>().expect("ResourceType missing from Bus");
let _ = value;
}
}

// rust.json/Ranvier JSON Route
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_15_rust_ranvier_json_route {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
async fn snippet(handler: Axon<(), Vec<String>, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .bind("127.0.0.1:3000")
    .get_json_out("/api/resource", handler)
    .run(())
    .await?;
Ok(())
}
}

// rust.json/Ranvier try_outcome
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_16_rust_ranvier_try_outcome {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
fn snippet() -> Outcome<u32, String> {
let expression: Result<u32, String> = Ok(1);
use ranvier_core::try_outcome;
let value = try_outcome!(expression);
Outcome::Next(value)
}
}

// rust.json/Ranvier Transition Test
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_17_rust_ranvier_transition_test {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct MyTransition;
#[async_trait::async_trait]
impl Transition<String, String> for MyTransition {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: String, _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::Next(_input)
    }
}
#[tokio::test]
async fn test_transition_name() {
    let transition = MyTransition;
    let input = String::from("input");
    let mut bus = Bus::new();

    let result = transition.run(input, &(), &mut bus).await;

    match result {
        Outcome::Next(output) => {
            assert!(true, "expected output");
        }
        Outcome::Fault(e) => panic!("unexpected fault: {e:?}"),
        _ => panic!("unexpected outcome"),
    }
}
}

// #[transition] (input)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_18_transition_input {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(input: Input) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, ()>::new("form").then(step_name);
}
}

// #[transition] (no parameters)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_19_transition_no_parameters {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name() -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, ()>::new("form").then(step_name);
}
}

// #[transition] (input, resources)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_20_transition_input_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(input: Input, resources: &Resources) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// #[transition] (input, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_21_transition_input_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(input: Input, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, ()>::new("form").then(step_name);
}
}

// #[transition] (input, resources, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_22_transition_input_resources_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(input: Input, resources: &Resources, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// #[transition] (resources)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_23_transition_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(resources: &Resources) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// #[transition] (Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_24_transition_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, ()>::new("form").then(step_name);
}
}

// #[transition] (resources, Bus)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_25_transition_resources_bus {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition]
async fn step_name(resources: &Resources, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// #[transition] (input, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_26_transition_input_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition(resources = Resources)]
async fn step_name(input: Input) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// #[transition] (no parameters, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_27_transition_no_parameters_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition(resources = Resources)]
async fn step_name() -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// #[transition] (Bus, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_28_transition_bus_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition(resources = Resources)]
async fn step_name(bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(todo!())
}
fn attach() {
    let _ = Axon::<(), (), String, Resources>::new("form").then(step_name);
}
}

// #[transition] (input, Bus, resources = Type)
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_29_transition_input_bus_resources_type {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
type Input = String;
type Output = String;
#[derive(Clone)]
struct Resources;
use ranvier::prelude::*;

#[transition(resources = Resources)]
async fn step_name(input: Input, bus: &mut Bus) -> Outcome<Output, String> {
    Outcome::next(input)
}
fn attach() {
    let _ = Axon::<Input, Input, String, Resources>::new("form").then(step_name);
}
}

// Manual Transition
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_30_manual_transition {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
type Input = String;
type Output = String;
use ranvier::prelude::*;
use async_trait::async_trait;

#[derive(Clone)]
struct MyStep;

#[async_trait]
impl Transition<Input, Output> for MyStep {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: Input,
        _res: &(),
        _bus: &mut Bus,
    ) -> Outcome<Output, String> {
        Outcome::Next(input.into())
    }
}
fn attach() {
    let _ = Axon::<Input, Input, String>::new("manual").then(MyStep);
}
}

// Transition with Resources
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_31_transition_with_resources {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Request;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Response;
struct Repository;
impl Repository {
    async fn find(&self, _request: &Request) -> Result<Response, std::io::Error> { Ok(Response) }
}
struct AppResources {
    repository: Repository,
}
use ranvier::prelude::*;
use async_trait::async_trait;

#[derive(Clone)]
struct DbStep;

#[async_trait]
impl Transition<Request, Response> for DbStep {
    type Error = String;
    type Resources = AppResources;

    async fn run(
        &self,
        input: Request,
        res: &AppResources,
        _bus: &mut Bus,
    ) -> Outcome<Response, String> {
        match res.repository.find(&input).await {
            Ok(found) => Outcome::Next(found),
            Err(error) => Outcome::Fault(error.to_string()),
        }
    }
}
fn attach() {
    let _ = Axon::<Request, Request, String, AppResources>::new("resources").then(DbStep);
}
}

// Branching Transition
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_32_branching_transition {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
type Input = String;
type Output = String;
const condition: bool = true;
use ranvier::prelude::*;
use async_trait::async_trait;

#[derive(Clone)]
struct RouterStep;

#[async_trait]
impl Transition<Input, Output> for RouterStep {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: Input,
        _res: &(),
        _bus: &mut Bus,
    ) -> Outcome<Output, String> {
        if condition {
            Outcome::Next(input.into())
        } else {
            match serde_json::to_value(&input) {
                Ok(payload) => Outcome::Branch("alternate_path".into(), Some(payload)),
                Err(_) => Outcome::Fault("Branch input could not be encoded".to_string()),
            }
        }
    }
}
fn attach() {
    let _ = Axon::<Input, Input, String>::new("branch").then(RouterStep);
}
}

// Simple Pipeline
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_33_simple_pipeline {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn step_one() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
#[transition]
async fn step_two(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
fn snippet() {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("pipeline_name")
    .then(step_one)
    .then(step_two);
let _ = axon;
}
}

// Multi-Step Axon
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_34_multi_step_axon {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn validate(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
#[transition]
async fn transform(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
#[transition]
async fn persist(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
async fn snippet(input: String) {
use ranvier::prelude::*;

let axon = Axon::<String, String, String>::new("name")
    .then(validate)
    .then(transform)
    .then(persist);

let mut bus = Bus::new();
let report = axon.execute(input, &(), &mut bus).await;
// Inspect durability and cleanup before deciding whether an effect can be retried.
println!("Execution report: {:?}", report);
}
}

// Parallel Execution
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_35_parallel_execution {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Input;
#[transition]
async fn parse_input(input: Input) -> Outcome<Input, String> {
    Outcome::Next(input)
}
#[derive(Clone)]
struct EnrichA;
#[async_trait::async_trait]
impl Transition<Input, Input> for EnrichA {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: Input, _: &(), _: &mut Bus) -> Outcome<Input, String> {
        Outcome::Next(_input)
    }
}
#[derive(Clone)]
struct EnrichB;
#[async_trait::async_trait]
impl Transition<Input, Input> for EnrichB {
    type Error = String;
    type Resources = ();
    async fn run(&self, _input: Input, _: &(), _: &mut Bus) -> Outcome<Input, String> {
        Outcome::Next(_input)
    }
}
#[transition]
async fn merge_results(input: Input) -> Outcome<Input, String> {
    Outcome::Next(input)
}
fn snippet() {
use ranvier::prelude::*;
use std::sync::Arc;

let axon = Axon::<Input, Input, String>::new("name")
    .then(parse_input)
    .parallel(
        vec![Arc::new(EnrichA), Arc::new(EnrichB)],
        ParallelStrategy::AllMustSucceed,
    )
    .then(merge_results);
let _ = axon;
}
}

// Saga Compensation
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_36_saga_compensation {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn create_order() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
#[transition]
async fn process_payment(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
#[transition]
async fn reserve_inventory(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
#[transition]
async fn schedule_shipping(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
#[transition]
async fn refund_payment(input: String) -> Outcome<(), String> {
    Outcome::Next(())
}
#[transition]
async fn release_inventory(input: String) -> Outcome<(), String> {
    Outcome::Next(())
}
fn snippet() {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("order-pipeline")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(create_order)
    .then_compensated(process_payment, refund_payment)
    .then_compensated(reserve_inventory, release_inventory)
    .then(schedule_shipping);
let _ = axon;
}
}

// Insert Bus Capability
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_37_insert_bus_capability {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct MyCapability;
impl MyCapability {
    fn new() -> Self { Self }
}
fn snippet() {
use ranvier::prelude::*;

let mut bus = Bus::new();
bus.insert(MyCapability::new());

// Read it back in a transition with an owned value
let cap = bus.get_cloned::<MyCapability>().unwrap();
let _ = cap;
}
}

// Custom Capability Struct
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_38_custom_capability_struct {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;

#[derive(Debug, Clone)]
struct AppConfig {
    db_url: String,
    max_retries: u32,
}

impl AppConfig {
    fn new(db_url: impl Into<String>, max_retries: u32) -> Self {
        Self {
            db_url: db_url.into(),
            max_retries,
        }
    }
}

// Usage:
// bus.insert(AppConfig::new("postgres://...", 3));
// let config = bus.require::<AppConfig>();
}

// Bus Access Patterns
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_39_bus_access_patterns {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct AppConfig;
fn snippet(bus: &mut Bus) -> Outcome<(), String> {
// Option 1: bus.read() — returns Option<&T> (reference, for inspection)
let maybe_config = bus.read::<AppConfig>();

// Option 2: bus.get_cloned() — returns Result<T, BusAccessError> (owned value)
let config = bus.get_cloned::<AppConfig>().unwrap();

// Option 3: bus.require() — panics if missing, use when guaranteed
let config = bus.require::<AppConfig>();

// Option 4: bus.try_require() — Option<&T>; return a Fault when it is missing
let Some(config) = bus.try_require::<AppConfig>() else {
    return Outcome::Fault("AppConfig not found in bus".to_string());
};
let _ = (maybe_config, config);
Outcome::Next(())
}
}

// DLQ Retry Policy
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_43_dlq_retry_policy {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn process_step() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
fn snippet() {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("name")
    .then(process_step)
    .with_dlq_policy(DlqPolicy::RetryThenDlq {
        max_attempts: 3,
        backoff_ms: 100,
    });
let _ = axon;
}
}

// DLQ Send Immediately
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_44_dlq_send_immediately {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn process_step() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
fn snippet() {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("name")
    .then(process_step)
    .with_dlq_policy(DlqPolicy::SendToDlq);
let _ = axon;
}
}

// State Persistence
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_45_state_persistence {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn step_one() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
#[transition]
async fn step_two(input: String) -> Outcome<String, String> {
    Outcome::Next(input)
}
fn snippet() {
use ranvier::prelude::*;

let axon = Axon::simple::<String>("name")
    .then(step_one)
    .then(step_two)
    .with_persistence_store(InMemoryPersistenceStore::new());

// Use a durable store (for example PostgresPersistenceStore) to resume after a restart
let _ = axon;
}
}

// HTTP Server
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_46_http_server {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;

#[transition]
async fn hello() -> Outcome<String, String> {
    Outcome::Next("Hello, Ranvier!".to_string())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // #[transition] makes `hello` a value, so the Axon needs another name.
    let app = Axon::simple::<String>("Hello")
        .then(hello);

    Ranvier::http()
        .bind("127.0.0.1:3000")
        .route("/", app)
        .run(())
        .await
        .map_err(|e| anyhow::anyhow!("{}", e))?;

    Ok(())
}
}

// Guard Pipeline
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_47_guard_pipeline {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[transition]
async fn business_logic() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
fn snippet() {
use ranvier::prelude::*;

let guarded = Axon::simple::<String>("Guarded API")
    .then(CorsGuard::<()>::permissive())
    .then(RateLimitGuard::<()>::new(100, 60_000))
    .then(SecurityHeadersGuard::<()>::new(SecurityPolicy::default()))
    .then(business_logic);
let _ = guarded;
}
}

// IAM / JWT Auth
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_48_iam_jwt_auth {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct JwtVerifier;
#[async_trait::async_trait]
impl IamVerifier for JwtVerifier {
    async fn verify(&self, _token: &str) -> Result<IamIdentity, IamError> { Ok(IamIdentity::new("user")) }
}
#[transition]
async fn admin_dashboard() -> Outcome<String, String> {
    Outcome::Next(String::new())
}
async fn snippet() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

let admin_api = Axon::simple::<String>("Admin API")
    .with_iam(
        IamPolicy::RequireRole("admin".into()),
        JwtVerifier,
    )
    .then(admin_dashboard);

Ranvier::http()
    .bind("127.0.0.1:3000")
    .route("/admin", admin_api)
    .run(())
    .await?;
Ok(())
}
}

// try_outcome! Macro
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_49_try_outcome_macro {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier_core::try_outcome;
use ranvier::prelude::*;

#[transition]
async fn parse_amount(input: String) -> Outcome<u64, String> {
    let value = try_outcome!(input.parse::<u64>(), "amount is not a number");
    Outcome::Next(value)
}
fn attach() {
    let _ = Axon::<String, String, String>::new("parse").then(parse_amount);
}
}

// Outcome Combinators
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_50_outcome_combinators {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
fn fallible_call() -> Result<i32, String> { Ok(1) }
fn snippet() {
use ranvier::prelude::*;

let result = Outcome::from_result(fallible_call())
    .map_fault(|e| format!("wrapped: {e}"))
    .and_then(|v| if v > 0 {
        Outcome::Next(v)
    } else {
        Outcome::Fault("must be positive".into())
    });
let _ = result;
}
}

// JSON Outcome Helper
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_51_json_outcome_helper {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
fn snippet() -> ranvier::prelude::Outcome<String, String> {
let result = "done";
use ranvier::prelude::*;

json_outcome(&serde_json::json!({ "status": "ok", "data": result }))
}
}

// Typed JSON Routes
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_52_typed_json_routes {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Item;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateItem;
async fn snippet(list_items: Axon<(), Vec<Item>, String>, create_item: Axon<CreateItem, Item, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier::prelude::*;

Ranvier::http()
    .bind("127.0.0.1:3000")
    .get_json_out("/api/items", list_items)
    .post_typed_json_out("/api/items", create_item)
    .run(())
    .await?;
Ok(())
}
}

// BusHttpExt Path Params
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_53_bushttpext_path_params {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
fn snippet(bus: &Bus) -> Outcome<u64, String> {
use ranvier_core::try_outcome;
use ranvier_http::BusHttpExt;

let user_id = try_outcome!(bus.path_param::<u64>("id"));
Outcome::Next(user_id)
}
}

// Saga with Compensation
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_54_saga_with_compensation {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct OrderRequest;
#[transition]
async fn validate_order(input: OrderRequest) -> Outcome<OrderRequest, String> {
    Outcome::Next(input)
}
#[transition]
async fn reserve_inventory(input: OrderRequest) -> Outcome<OrderRequest, String> {
    Outcome::Next(input)
}
#[transition]
async fn charge_payment(input: OrderRequest) -> Outcome<OrderRequest, String> {
    Outcome::Next(input)
}
#[transition]
async fn complete_order(input: OrderRequest) -> Outcome<OrderRequest, String> {
    Outcome::Next(input)
}
#[transition]
async fn release_inventory(input: OrderRequest) -> Outcome<(), String> {
    Outcome::Next(())
}
#[transition]
async fn refund_payment(input: OrderRequest) -> Outcome<(), String> {
    Outcome::Next(())
}
fn snippet() {
use ranvier::prelude::*;

let saga = Axon::typed::<OrderRequest, String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then(validate_order)
    .then_compensated(reserve_inventory, release_inventory)
    .then_compensated(charge_payment, refund_payment)
    .then(complete_order);
let _ = saga;
}
}

// Cascade Screening
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_55_cascade_screening {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Application;
#[transition]
async fn fast_check(input: Application) -> Outcome<Application, String> {
    Outcome::Next(input)
}
#[transition]
async fn medium_check(input: Application) -> Outcome<Application, String> {
    Outcome::Next(input)
}
#[transition]
async fn expensive_check(input: Application) -> Outcome<Application, String> {
    Outcome::Next(input)
}
fn snippet() {
use ranvier::prelude::*;

let screening = Axon::typed::<Application, String>("screening")
    .then(fast_check)      // O(1) instant check
    .then(medium_check)    // O(n) algorithm
    .then(expensive_check); // External API call
let _ = screening;
}
}

// Typed Pipeline
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_56_typed_pipeline {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Input;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct StageA;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct StageB;
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Output;
#[transition]
async fn stage_a(input: Input) -> Outcome<StageA, String> {
    Outcome::Next(StageA)
}
#[transition]
async fn stage_b(input: StageA) -> Outcome<StageB, String> {
    Outcome::Next(StageB)
}
#[transition]
async fn stage_c(input: StageB) -> Outcome<Output, String> {
    Outcome::Next(Output)
}
fn snippet() {
use ranvier::prelude::*;

// Types: Input → StageA → StageB → Output
let pipeline = Axon::typed::<Input, String>("pipeline")
    .then(stage_a)   // Input → StageA
    .then(stage_b)   // StageA → StageB
    .then(stage_c);  // StageB → Output
let _ = pipeline;
}
}

// Branch Routing
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod snippet_57_branch_routing {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, unreachable_code, non_upper_case_globals, clippy::all)]
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Request {
    category: String,
}
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Response;
impl From<Request> for Response {
    fn from(_: Request) -> Self { Response }
}
use ranvier::prelude::*;

#[transition]
async fn route_by_type(input: Request) -> Outcome<Response, String> {
    match input.category.as_str() {
        "urgent" => match serde_json::to_value(&input) {
            Ok(payload) => Outcome::Branch("urgent_path".into(), Some(payload)),
            Err(_) => Outcome::Fault("Branch input could not be encoded".to_string()),
        },
        "normal" => Outcome::Next(input.into()),
        _ => Outcome::Fault("Unknown category".into()),
    }
}
fn attach() {
    let _ = Axon::<Request, Request, String>::new("route").then(route_by_type);
}
}
