// Generated from docs/03_guides/cookbook/inspector_production.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook/inspector_production.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(schematic: Schematic) {
let inspector = Inspector::new(schematic, 3001)
    .with_mode("prod")
    .with_auth_enforcement(true)
    .with_require_tenant_for_internal(true);
}
}
