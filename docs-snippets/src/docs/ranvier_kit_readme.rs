// Generated from ranvier/kit/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/kit/README.md block 01: same code as docs/03_guides/quickstart.md block 01

// ranvier/kit/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;

#[transition(schema)]
async fn echo(input: String, _resources: &(), _bus: &mut Bus) -> Outcome<String, String> {
    Outcome::next(input)
}
}
