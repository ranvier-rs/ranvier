// Generated from docs/03_guides/otel_ops_playbook_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/otel_ops_playbook_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn build(schematic: Schematic) {
// ranvier-inspector 설정에서:
// RANVIER_TELEMETRY_REDACT_MODE=public (또는 off, strict)
let inspector = Inspector::new(schematic, 9090)
    .with_redaction_policy_from_env();
}
}

// docs/03_guides/otel_ops_playbook_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug)]
struct Error;
#[derive(Clone)]
struct TenantContext { id: String }
// Ranvier transition에서
#[transition]
async fn handle(_: (), _: &(), bus: &mut Bus) -> Outcome<String, Error> {
    let tenant = bus.get_cloned::<TenantContext>().map(|t| t.id).unwrap_or_default();
    let span = tracing::info_span!("handle", tenant.id = %tenant);
    let _entered = span.enter();
    Outcome::Next("ok".to_string())
}
}
