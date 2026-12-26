# Ranvier Inspector (`ranvier-inspector`)

HTTP endpoint for handling stopped Ranvier workflows: list them, see why they stopped, and act on them with approval.
It also serves the circuit's structure, metrics, stalled nodes, dead letters, stored traces and data lineage.

## Features

- **Operations**: open workflows, diagnosis, operator actions as one atomic store call, and approvals bound to the request's hash (`Inspector::with_state_inspector`, `with_ops_surface`, `with_approval_store`).
- **Metrics**: `ranvier_inspector::layer()` measures every node of every Axon in the process; `/metrics` exports throughput, errors and p50/p95/p99 latency for Prometheus. For traces and metrics over OTLP use `ranvier-observe`.
- **Stall detection**: nodes that run longer than `RANVIER_INSPECTOR_STALL_THRESHOLD_MS` (default 30000).
- **Access**: a bearer token per principal with a highest role, optional tenant header check, redaction of sensitive keys.

## Endpoints

| Method | Path | Served in production |
|--------|------|----------------------|
| GET | `/healthz` | yes |
| GET | `/schematic` | yes |
| GET | `/metrics` | yes |
| GET | `/api/v1/open` | with `with_ops_surface()` |
| GET | `/api/v1/diagnosis/:trace_id` | with `with_ops_surface()` |
| POST | `/api/v1/actions/:trace_id` | with `with_ops_surface()` |
| GET | `/api/v1/approvals` | with `with_ops_surface()` |
| POST | `/api/v1/approvals/:id/approve`, `/api/v1/approvals/:id/reject` | with `with_ops_surface()` |
| GET | `/api/v1/state/:trace_id` | no |
| POST | `/api/v1/state/:trace_id/resume` | no |
| GET | `/api/v1/dlq` | no |
| GET | `/api/v1/stalls` | no |
| GET | `/api/v1/traces/stored` | no |
| GET | `/api/v1/lineage/:trace_id` | no |

The development-time routes (request relay, breakpoints, `/debug/*`, quick view, live events, trace projections, per-node
metrics API, route schema and samples) were removed in 0.56; see the [CHANGELOG](../../docs/CHANGELOG.md).

## Usage

<!-- docs-snippet
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
@@block@@
Ok(())
}
-->

```rust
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
```

## Production Policy

- The production-aware path consumes core's exact `development` / `production` profile. Development defaults to loopback; Production requires an explicit bind address.
- Production exposes public read-only routes and `/metrics`; the operations routes are served only with `with_ops_surface()`, and the other internal routes are hidden.
- Production requires a bearer token. `Inspector::allow_unauthenticated()` remains a legacy compatibility flag and is not a typed acknowledgement; only an applicable, reviewed, expiring core acknowledgement can authorize the validated path.
- When a bearer token is configured, every Inspector route requires `Authorization: Bearer <token>`.
- Empty bearer tokens are treated as disabled.
- Development keeps permissive CORS for local browser tools; Production does not add permissive CORS headers.

`with_mode[_from_env]` and direct `serve()` retain the 0.51.x compatibility
path during the migration window. New deployments should use the validated
path above so invalid/conflicting legacy modes and unsafe policy are aggregated
before listener bind.

## Examples

- [`inspector-demo`](../../examples/inspector-demo/) — circuit structure, node metrics and stalls of a running Axon

## MSRV

- Rust `1.93.0` or newer (Edition 2024).
