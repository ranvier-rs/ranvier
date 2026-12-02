# Ranvier Compliance (`ranvier-compliance`)

> **Deprecated since 0.53.0.** This crate is no longer developed and will be removed after the deprecation window (two minor releases and at least 90 days after 0.53.0). Use a dedicated data-protection library and your own redaction types.

Compliance helpers and policy enforcement primitives for Ranvier.

## Key Components

| Component | Purpose |
|---|---|
| `Sensitive<T>` | Wrapper that masks data in `Display`/`Debug` output |
| `ClassificationLevel` | 4-level data classification (Public, Internal, Confidential, Restricted) |
| `PiiDetector`, `FieldNamePiiDetector` | PII detection trait and field-name pattern detector (email, phone, SSN, credit card, etc.) |
| `Redact` trait | Custom redaction strategy for domain types |
| `ErasureRequest` | GDPR right-to-erasure support primitives |

## Usage

<!-- docs-snippet
fn _example() {
@@block@@
}
-->

```rust
use ranvier_compliance::*;

let email = Sensitive::with_classification("user@example.com", ClassificationLevel::Confidential);
println!("{}", email); // prints "[REDACTED]"

let detector = FieldNamePiiDetector::default();
assert!(detector.contains_pii("phone_number"));
let found = detector.scan_value(&serde_json::json!({ "email": "a@example.com", "nickname": "al" }));
// found: [PiiField { field_name: "email", category: "email", classification: Confidential }]
```

## Examples

- [`compliance-demo`](../../examples/compliance-demo/) — PII handling with Sensitive<T>, custom Redact, and PiiDetector

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
