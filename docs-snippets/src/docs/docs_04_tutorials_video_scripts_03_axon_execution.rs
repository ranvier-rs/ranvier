// Generated from docs/04_tutorials/video_scripts/03_axon_execution.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/04_tutorials/video_scripts/03_axon_execution.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn build_my_pipeline() -> Axon<(), (), String> { todo!() }
#[test] #[ignore = "docs-snippets: compile-only"]
fn schematic_has_expected_transitions() {
    let axon = build_my_pipeline();
    let schematic = axon.schematic();
    assert!(schematic.nodes.iter().any(|node| node.label == "validate_input"));
    assert!(schematic.nodes.iter().any(|node| node.label == "process_data"));
}
}
