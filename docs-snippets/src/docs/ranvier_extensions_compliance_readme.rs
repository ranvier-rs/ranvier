// Generated from ranvier/extensions/compliance/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/extensions/compliance/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
fn _example() {
use ranvier_compliance::*;

let email = Sensitive::with_classification("user@example.com", ClassificationLevel::Confidential);
println!("{}", email); // prints "[REDACTED]"

let detector = FieldNamePiiDetector::default();
assert!(detector.contains_pii("phone_number"));
let found = detector.scan_value(&serde_json::json!({ "email": "a@example.com", "nickname": "al" }));
// found: [PiiField { field_name: "email", category: "email", classification: Confidential }]
}
}
