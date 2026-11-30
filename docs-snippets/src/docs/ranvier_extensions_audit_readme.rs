// Generated from ranvier/extensions/audit/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/extensions/audit/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example(hmac_key: &[u8], bus: &mut ranvier_core::Bus) -> Result<(), ranvier_audit::AuditError> {
use ranvier_audit::AuditLogger;
use ranvier_audit::file_sink::FileAuditSink;

let sink = FileAuditSink::new("audit.log", hmac_key).await?;
let logger = AuditLogger::new(sink);
bus.insert(logger); // Available to all downstream Transitions
Ok(())
}
}

// ranvier/extensions/audit/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CreateUserInput { name: String }
#[derive(Clone)]
struct CreateUser;
#[async_trait::async_trait]
impl Transition<CreateUserInput, String> for CreateUser {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: CreateUserInput, _resources: &(), _bus: &mut Bus) -> Outcome<String, String> {
        Outcome::next(input.name)
    }
}
fn _example() {
use ranvier_audit::{AuditAction, AuditActor, AuditLog, InMemoryAuditSink};
use std::sync::Arc;

let sink = Arc::new(InMemoryAuditSink::new());
let create_user = Axon::typed::<CreateUserInput, String>("user-create")
    .then(CreateUser)
    .then(AuditLog::new(sink.clone(), AuditAction::Create, "users"));

let mut bus = Bus::new();
bus.provide(AuditActor::User {
    id: "u-1".into(),
    name: "Alice".into(),
});
}
}
