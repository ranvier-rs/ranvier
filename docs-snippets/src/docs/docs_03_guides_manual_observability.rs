// Generated from docs/03_guides/manual_observability.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/manual_observability.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn serve() -> Result<(), std::io::Error> {
use ranvier_core::schematic::Schematic;
use ranvier_inspector::Inspector;

let inspector = Inspector::new(Schematic::new("checkout"), 9090)
    .with_mode_from_env()
    .with_bearer_token_from_env()
    .with_trace_registry_config(Default::default());

inspector.serve().await?;
Ok(())
}
}
