// Generated from docs/03_guides/cookbook_http_ingress_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_http_ingress_ko.md block 01: same code as docs/03_guides/cookbook_http_ingress.md block 01

// docs/03_guides/cookbook_http_ingress_ko.md block 02: same code as docs/03_guides/cookbook_http_ingress.md block 02

// docs/03_guides/cookbook_http_ingress_ko.md block 03: same code as docs/03_guides/cookbook_http_ingress.md block 03

// docs/03_guides/cookbook_http_ingress_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_core::prelude::*;
use ranvier_http::prelude::*;
fn _example(bus: &Bus) {
// 경로 파라미터를 소유된 String으로 읽기
let id: Option<String> = bus.get_cloned::<PathParams>().ok()
    .and_then(|params| params.get("id").map(|s| s.to_string()));

// 경로 파라미터를 Uuid로 파싱
let uuid: Option<uuid::Uuid> = bus.get_cloned::<PathParams>().ok()
    .and_then(|params| params.get("id").and_then(|s| s.parse().ok()));
}
}

// docs/03_guides/cookbook_http_ingress_ko.md block 05: same code as docs/03_guides/cookbook_http_ingress.md block 05

// docs/03_guides/cookbook_http_ingress_ko.md block 06: same code as docs/03_guides/cookbook_http_ingress.md block 06

// docs/03_guides/cookbook_http_ingress_ko.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_runtime::Axon;
async fn _example(
    list_products: Axon<(), String, String, ()>,
    get_product: Axon<(), String, String, ()>,
    create_product: Axon<(), String, String, ()>,
    update_product: Axon<(), String, String, ()>,
    delete_product: Axon<(), String, String, ()>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_http::{guards, prelude::*};
use ranvier_guard::prelude::*;

Ranvier::http()
    // Global: every request gets these
    .guard(RequestIdGuard::<()>::new())
    .guard(AccessLogGuard::<()>::new())
    .guard(CorsGuard::<()>::permissive())
    // 읽기 엔드포인트: 추가 Guard 없음
    .get("/api/products", list_products)
    .get("/api/products/:id", get_product)
    // 쓰기 엔드포인트: 라우트별 Guard
    .post_with_guards("/api/products", create_product, guards![
        ContentTypeGuard::<()>::json(),
        RequestSizeLimitGuard::<()>::max_2mb(),
    ])
    .put_with_guards("/api/products/:id", update_product, guards![
        ContentTypeGuard::<()>::json(),
    ])
    .delete("/api/products/:id", delete_product)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress_ko.md block 08: same code as docs/03_guides/cookbook_http_ingress.md block 08

// docs/03_guides/cookbook_http_ingress_ko.md block 09: same code as docs/03_guides/cookbook_http_ingress.md block 09

// docs/03_guides/cookbook_http_ingress_ko.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
use ranvier_runtime::Axon;
async fn _example(data_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .serve_assets(
        "/assets",
        StaticAssetSource::directory("./build/assets"),
        StaticAssetPolicy::public_assets()
            .immutable_cache()          // 해시된 파일명에 max-age=31536000 적용
            .serve_precompressed()      // .br / .gz 파일 우선 확인
            .enable_range_requests(),   // Range: bytes=X-Y 지원 (206 응답)
    )
    .serve_spa_shell(
        StaticShell::file("./build/index.html")
            .cache_control("no-store")
            .exclude_prefix("/api")
            .exclude_prefix("/events")
            .exclude_prefix("/ws"),
    )
    .get("/api/data", data_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress_ko.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_http::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
// 여전히 지원되지만, 이제는 compatibility shim으로 취급됩니다.
Ranvier::http()
    .serve_dir("/assets", "./build/assets")
    .spa_fallback("./build/index.html")
    .run(())
    .await?;
Ok(())
}
}

// docs/03_guides/cookbook_http_ingress_ko.md block 12: same code as docs/03_guides/cookbook_http_ingress.md block 12

// docs/03_guides/cookbook_http_ingress_ko.md block 13: same code as docs/03_guides/cookbook_http_ingress.md block 13

// docs/03_guides/cookbook_http_ingress_ko.md block 14: same code as docs/03_guides/cookbook_http_ingress.md block 14

// docs/03_guides/cookbook_http_ingress_ko.md block 15: same code as docs/03_guides/cookbook_http_ingress.md block 15
