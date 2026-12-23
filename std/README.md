# Ranvier Std (`ranvier-std`)

> **Deprecated in 0.55.** This crate is removed in 0.56 without a replacement. Write the step as an ordinary `Transition`.

Standard transition nodes and utility helpers for Ranvier circuits.

## Guard Transition Nodes

Guard nodes (provided by the `ranvier-guard` crate) are `Transition<T, T>` — they pass input through on success or return `Fault` on rejection.
Every guard is visible in the Schematic as a named node.

| Guard | Purpose |
|---|---|
| `CorsGuard` | Validates request origin against allowed origins |
| `RateLimitGuard` | Per-client token-bucket rate limiting |
| `SecurityHeadersGuard` | Injects HSTS, CSP, X-Frame-Options into Bus |
| `IpFilterGuard` | Allow-list / deny-list IP filtering |

<!-- docs-snippet
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Request;
#[ranvier_macros::transition]
async fn business_logic(input: Request) -> ranvier_core::Outcome<String, String> {
    let _ = ();
    todo!()
}
fn _example(cors_config: ranvier_guard::CorsConfig) {
@@block@@
}
-->

```rust
use ranvier_guard::prelude::*;
use ranvier_runtime::Axon;

let pipeline = Axon::<Request, Request, String>::new("Guarded API")
    .then(CorsGuard::new(cors_config))
    .then(RateLimitGuard::new(100, 60_000))  // 100 req/min
    .then(IpFilterGuard::allow_list(["127.0.0.1"]))
    .then(business_logic);
```

## Examples

- No maintained example covers this crate since the 0.53 example reduction; see the crate documentation.

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
