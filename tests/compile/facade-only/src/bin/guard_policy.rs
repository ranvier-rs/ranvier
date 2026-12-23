//! The two guards of `ranvier-http` are reachable through the facade alone.

use ranvier::guard::{AuthGuard, IdempotencyGuard};
use ranvier::prelude::*;

fn guarded_ingress() -> HttpIngress<()> {
    Ranvier::http::<()>()
        .guard(AuthGuard::<()>::bearer(vec!["token".to_string()]))
        .guard(IdempotencyGuard::<()>::ttl_5min())
}

fn main() {
    let _contract: fn() -> HttpIngress<()> = guarded_ingress;
}
