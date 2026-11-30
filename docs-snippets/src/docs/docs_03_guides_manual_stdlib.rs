// Generated from docs/03_guides/manual_stdlib.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/manual_stdlib.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::Axon;
fn build() {
use ranvier_std::prelude::*;

Axon::new("LogicLoop")
  .then(FilterNode::new(|x: &i32| *x > 100))
  .then(LogNode::new("Validated input!", "info"))
  .then(MathNode::new(MathOperation::Add, 10));
}
}
