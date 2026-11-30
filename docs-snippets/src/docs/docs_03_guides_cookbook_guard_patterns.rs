// Generated from docs/03_guides/cookbook_guard_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_guard_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(health_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::prelude::*;
use ranvier_guard::prelude::*;

Ranvier::http()
    .guard(RequestIdGuard::<()>::new())
    .guard(AccessLogGuard::<()>::new())
    .guard(CorsGuard::<()>::new(CorsConfig {
        allowed_origins: vec!["https://app.example.com".into()],
        allowed_methods: vec!["GET".into(), "POST".into(), "PUT".into(), "DELETE".into()],
        allowed_headers: vec!["Content-Type".into(), "Authorization".into()],
        max_age_seconds: 86400,
        allow_credentials: true,
    }))
    .guard(SecurityHeadersGuard::<()>::new(SecurityPolicy::default()))
    .guard(CompressionGuard::<()>::new().prefer_brotli())
    .get("/api/health", health_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(
    order_circuit: Axon<(), String, String, ()>,
    list_circuit: Axon<(), String, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{guards, prelude::*};
use ranvier_guard::prelude::*;

Ranvier::http()
    .guard(AccessLogGuard::<()>::new())             // global — all routes
    .guard(CorsGuard::<()>::permissive())           // global — all routes
    .post_with_guards("/api/orders", order_circuit, guards![
        ContentTypeGuard::<()>::json(),             // per-route — POST only
        IdempotencyGuard::<()>::ttl_5min(),         // per-route — POST only
        RequestSizeLimitGuard::<()>::max_2mb(),     // per-route — POST only
    ])
    .get("/api/orders", list_circuit)               // no extra guards
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use serde::{Deserialize, Serialize};

/// Bus type: API version extracted from the Accept header.
#[derive(Debug, Clone)]
pub struct ApiVersion(pub String);

/// Guard that rejects requests without a supported API version.
#[derive(Debug, Clone)]
pub struct ApiVersionGuard<T> {
    supported: Vec<String>,
    _marker: std::marker::PhantomData<T>,
}

impl<T> ApiVersionGuard<T> {
    pub fn new(supported: Vec<String>) -> Self {
        Self {
            supported,
            _marker: std::marker::PhantomData,
        }
    }
}

#[async_trait]
impl<T: Send + Sync + 'static> Transition<T, T> for ApiVersionGuard<T> {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        let version = bus.get_cloned::<ApiVersion>()
            .map(|v| v.0)
            .unwrap_or_default();

        if self.supported.contains(&version) {
            Outcome::next(input)
        } else {
            Outcome::fault(format!(
                "406 Not Acceptable: API version '{}' not supported",
                version
            ))
        }
    }
}
}

// docs/03_guides/cookbook_guard_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_runtime::Axon;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
struct CreateOrder { product_id: String }
fn order_pipeline() -> Axon<CreateOrder, String, String, ()> { todo!() }
fn get_order_pipeline() -> Axon<(), String, String, ()> { todo!() }
async fn _example(database_url: String) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{PathParams, prelude::*};
use ranvier_guard::prelude::*;
use sqlx::PgPool;

let pool = PgPool::connect(&database_url).await?;

Ranvier::http()
    .bind("0.0.0.0:8080")
    .bus_injector({
        let pool = pool.clone();
        move |parts: &http::request::Parts, bus: &mut Bus| {
            // Application data
            bus.insert(pool.clone());
            // Path parameters (auto-extracted by HttpIngress)
            if let Some(params) = parts.extensions.get::<PathParams>() {
                bus.insert(params.clone());
            }
            // Request headers as Vec<(String, String)>
            let headers: Vec<(String, String)> = parts.headers.iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                .collect();
            bus.insert(headers);
        }
    })
    // Guards auto-inject their own Bus types (RequestOrigin, etc.)
    .guard(CorsGuard::<()>::permissive())
    .guard(AccessLogGuard::<()>::new())
    .post_typed("/api/orders", order_pipeline())
    .get("/api/orders/:id", get_order_pipeline())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
async fn _example(protected_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_guard::prelude::*;

// Simple token validation
let auth = AuthGuard::<()>::bearer(vec![
    std::env::var("API_TOKEN").expect("API_TOKEN must be set"),
]);

Ranvier::http()
    .guard(auth)
    .get("/api/protected", protected_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::{guards, prelude::*};
use ranvier_runtime::Axon;
async fn _example(admin_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_core::iam::IamPolicy;
use ranvier_guard::prelude::*;

let admin_auth = AuthGuard::<()>::bearer(vec!["admin-token".into()])
    .with_policy(IamPolicy::RequireRole("admin".into()));

Ranvier::http()
    .get_with_guards("/api/admin", admin_circuit, guards![admin_auth])
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
struct Claims { sub: String, role: String }
fn validate_jwt(_token: &str) -> Result<Claims, String> { todo!() }
fn _example() {
use ranvier_core::iam::IamIdentity;
use ranvier_guard::prelude::*;

let jwt_auth = AuthGuard::<()>::custom(|header_value| {
    let token = header_value
        .strip_prefix("Bearer ")
        .ok_or("expected Bearer scheme")?;
    // Your JWT validation logic here
    let claims = validate_jwt(token).map_err(|e| e.to_string())?;
    Ok(IamIdentity::new(&claims.sub).with_role(&claims.role))
});
}
}

// docs/03_guides/cookbook_guard_patterns.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(
    list_users: Axon<(), String, String, ()>,
    create_user: Axon<(), String, String, ()>,
    health_circuit: Axon<(), String, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{guards, prelude::*};
use ranvier_guard::prelude::*;
use std::time::Duration;

let api_token = std::env::var("API_TOKEN").expect("API_TOKEN required");

Ranvier::http()
    .bind("0.0.0.0:8080")
    // --- Global Guards (all routes) ---
    .guard(RequestIdGuard::<()>::new())
    .guard(AccessLogGuard::<()>::new().redact_paths(vec!["/auth/login".into()]))
    .guard(CorsGuard::<()>::new(CorsConfig {
        allowed_origins: vec!["https://app.example.com".into()],
        ..Default::default()
    }))
    .guard(SecurityHeadersGuard::<()>::new(
        SecurityPolicy::default().with_csp("default-src 'self'"),
    ))
    .guard(RateLimitGuard::<()>::new(100, 60_000))  // 100 req/min
    .guard(CompressionGuard::<()>::new().prefer_brotli())
    // --- Auth-protected routes ---
    .get_with_guards("/api/users", list_users, guards![
        AuthGuard::<()>::bearer(vec![api_token.clone()]),
    ])
    .post_with_guards("/api/users", create_user, guards![
        AuthGuard::<()>::bearer(vec![api_token.clone()]),
        ContentTypeGuard::<()>::json(),
        RequestSizeLimitGuard::<()>::max_2mb(),
        IdempotencyGuard::<()>::ttl_5min(),
    ])
    // --- Public routes (no auth guard) ---
    .get("/health", health_circuit)
    .run(())
    .await?;
Ok(())
}
}
