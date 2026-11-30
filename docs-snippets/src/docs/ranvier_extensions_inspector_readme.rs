// Generated from ranvier/extensions/inspector/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/extensions/inspector/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_core::config::ResolvedRuntimeConfig;
use ranvier_core::runtime_policy::RuntimeProfile;
use ranvier_core::schematic::Schematic;
use ranvier_inspector::Inspector;
use std::net::{IpAddr, Ipv4Addr};

let runtime = ResolvedRuntimeConfig::load_for(RuntimeProfile::Production)?;
let inspector = Inspector::new(Schematic::new("checkout"), 9090)
    .with_runtime_profile(runtime.profile())
    .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
    .with_bearer_token_from_env()
    .validate(&runtime)?;

inspector.serve().await?;
Ok(())
}
}
