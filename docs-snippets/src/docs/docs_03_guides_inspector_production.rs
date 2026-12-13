// Generated from docs/03_guides/inspector_production.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/inspector_production.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use ranvier_inspector::CredentialRole;
fn _example(schematic: Schematic, alice_token: String, status_token: String, bot_token: String) {
let inspector = Inspector::new(schematic, 3001)
    .with_mode("prod")
    .with_principal_credential("oncall-alice", CredentialRole::Operator, alice_token)
    .with_principal_credential("status-page", CredentialRole::Viewer, status_token)
    // An agent (for example `ranvier ops mcp`): operator reads, and every
    // write it requests waits for a person's approval.
    .with_agent_credential("ops-agent", bot_token)
    // Serve the operations routes (open list, diagnosis, actions, approvals)
    // in production; refused at startup without principal credentials.
    .with_ops_surface();
}
}

// docs/03_guides/inspector_production.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(schematic: Schematic) {
let inspector = Inspector::new(schematic, 3001)
    .with_mode("prod")
    .with_auth_enforcement(true)
    .with_require_tenant_for_internal(true);
}
}
