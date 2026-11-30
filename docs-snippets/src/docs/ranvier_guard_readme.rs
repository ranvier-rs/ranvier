// Generated from ranvier/guard/README.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// ranvier/guard/README.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(hello_circuit: Axon<(), String, String>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_guard::prelude::*;
use ranvier_http::prelude::*;

Ranvier::http()
    .bind("127.0.0.1:3000")
    .guard(CorsGuard::<()>::new(CorsConfig::default()))
    .guard(CompressionGuard::<()>::new())
    .guard(RequestIdGuard::<()>::new())
    .guard(AuthGuard::<()>::bearer(vec!["my-token".into()]))
    .get("/api/hello", hello_circuit)
    .run(())
    .await
}
}

// ranvier/guard/README.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_guard::prelude::*;
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
async fn _example(
    public_circuit: Axon<(), String, String>,
    order_circuit: Axon<(), String, String>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::guards;

Ranvier::http()
    .guard(AuthGuard::<()>::bearer(vec!["token".into()]))
    .get("/api/public", public_circuit)
    .post_with_guards("/api/orders", order_circuit, guards![
        TimeoutGuard::<()>::secs_30(),
        ContentTypeGuard::<()>::json(),
        IdempotencyGuard::<()>::ttl_5min(),
    ])
    .run(())
    .await
}
}

// ranvier/guard/README.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_core::config::ResolvedRuntimeConfig;
use ranvier_core::runtime_policy::RuntimeProfile;
use ranvier_guard::{
    DistributedRateLimitConfig, DistributedRateLimitFailureMode,
    DistributedRateLimitGuard, RateLimitGuard,
};
use std::time::Duration;

let resolved = ResolvedRuntimeConfig::load_for(RuntimeProfile::Production)?;
let local = RateLimitGuard::<String>::new(100, 60_000)
    .with_bucket_ttl(Duration::from_secs(15 * 60));
let distributed = DistributedRateLimitConfig::new(
    std::env::var("REDIS_URL")?,
    100,
    Duration::from_secs(60),
)
.with_failure_mode(DistributedRateLimitFailureMode::FailClosed);

resolved.validate_startup(&[&local, &distributed])?;
let distributed = DistributedRateLimitGuard::<String>::connect(distributed).await?;
Ok(())
}
}
