// Generated from docs/02_api_spec/schematic_analysis.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/02_api_spec/schematic_analysis.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::core::timestamp::Timestamp;
use ranvier::core::schematic::{Edge, Node};
pub struct Schematic {
    pub schema_version: String,
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub generated_at: Option<Timestamp>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}
}

// docs/02_api_spec/schematic_analysis.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::core::metadata::StepMetadata;
use ranvier::core::schematic::{NodeKind, SourceLocation};
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub description: Option<String>,
    pub input_type: String,
    pub output_type: String,
    pub resource_type: String,
    pub metadata: StepMetadata,
    pub definition_source: Option<SourceLocation>,
    pub attachment_source: Option<SourceLocation>,
    // ... bus_capability, position, compensation_node_id, schemas, item_type, terminal
}
}

// docs/02_api_spec/schematic_analysis.md block 04
#[rustfmt::skip]
mod b04 {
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
fn _example() -> anyhow::Result<()> {
let axon = Axon::<(), (), String>::new("Sample")
    .then(StepA)
    .then(StepB);

let json = serde_json::to_string_pretty(axon.schematic())?;
Ok(())
}
}
