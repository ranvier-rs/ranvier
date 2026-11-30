// Generated from ranvier/macros/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/macros/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition(schema)]
async fn facade_schema_transition(
    input: String,
    _resources: &(),
    _bus: &mut Bus,
) -> Outcome<String, String> {
    Outcome::next(input)
}
}
