// Generated from docs/03_guides/cookbook_guard_patterns_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_guard_patterns_ko.md block 01: same code as docs/03_guides/cookbook_guard_patterns.md block 01

// docs/03_guides/cookbook_guard_patterns_ko.md block 02: same code as docs/03_guides/cookbook_guard_patterns.md block 02

// docs/03_guides/cookbook_guard_patterns_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier_core::prelude::*;
use serde::{Deserialize, Serialize};

/// Bus 타입: Accept 헤더에서 추출한 API 버전.
#[derive(Debug, Clone)]
pub struct ApiVersion(pub String);

/// 지원되는 API 버전이 없는 요청을 거부하는 Guard.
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
                "406 Not Acceptable: API 버전 '{}'은(는) 지원되지 않습니다",
                version
            ))
        }
    }
}
}

// docs/03_guides/cookbook_guard_patterns_ko.md block 04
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
            // 애플리케이션 데이터
            bus.insert(pool.clone());
            // 경로 파라미터 (HttpIngress가 자동 추출)
            if let Some(params) = parts.extensions.get::<PathParams>() {
                bus.insert(params.clone());
            }
            // 요청 헤더를 Vec<(String, String)>으로 변환
            let headers: Vec<(String, String)> = parts.headers.iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string()))
                .collect();
            bus.insert(headers);
        }
    })
    // Guard는 자체 Bus 타입(RequestOrigin 등)을 자동 주입
    .guard(CorsGuard::<()>::permissive())
    .guard(AccessLogGuard::<()>::new())
    .post_typed("/api/orders", order_pipeline())
    .get("/api/orders/:id", get_order_pipeline())
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_guard_patterns_ko.md block 05: same code as docs/03_guides/cookbook_guard_patterns.md block 05

// docs/03_guides/cookbook_guard_patterns_ko.md block 06: same code as docs/03_guides/cookbook_guard_patterns.md block 06

// docs/03_guides/cookbook_guard_patterns_ko.md block 07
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
        .ok_or("Bearer 스키마가 필요합니다")?;
    // JWT 검증 로직
    let claims = validate_jwt(token).map_err(|e| e.to_string())?;
    Ok(IamIdentity::new(&claims.sub).with_role(&claims.role))
});
}
}

// docs/03_guides/cookbook_guard_patterns_ko.md block 08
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
    // --- 공개 라우트 (인증 Guard 없음) ---
    .get("/health", health_circuit)
    .run(())
    .await?;
Ok(())
}
}
