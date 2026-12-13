// Generated from docs/manual/ranvier/operations.ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/manual/ranvier/operations.ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example(my_circuit: Axon<(), String, String, ()>) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use std::time::Duration;

Ranvier::http()
    .graceful_shutdown(Duration::from_secs(45))
    .get("/api", my_circuit)
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .on_start(|| println!("서버 시작"))
    .on_shutdown(|| println!("셧다운 완료"))
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .health_endpoint("/health")
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn check_database_connection() -> Result<(), String> {
    Ok(())
}
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .health_endpoint("/health")
    .health_check("database", |_resources| async {
        // Ok(()) 또는 Err(String) 반환
        check_database_connection().await
    })
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .health_endpoint("/health")
    .readiness_liveness_default()   // /ready, /live 추가
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example() {
let _ingress = Ranvier::http::<()>()
.readiness_liveness("/api/ready", "/api/live")
;
}
}

// docs/manual/ranvier/operations.ko.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
Ranvier::http()
    .request_id_layer()
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
type T = String;
struct LogRequestId;
#[async_trait::async_trait]
impl Transition<T, T> for LogRequestId {
    type Error = String;
    type Resources = ();
async fn run(&self, input: T, _res: &(), bus: &mut Bus) -> Outcome<T, String> {
    // RequestId(String)은 RequestIdGuard가 Bus에 넣습니다: .guard(RequestIdGuard::new())
    if let Ok(RequestId(request_id)) = bus.get_cloned::<RequestId>() {
        tracing::info!(%request_id, "요청 처리 중");
    }
    Outcome::next(input)
}
}
}

// docs/manual/ranvier/operations.ko.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let config = RanvierConfig::load()?;
config.init_logging();

Ranvier::http()
    .config(&config)   // 바인드 주소, 셧다운 타임아웃, 텔레메트리 적용
    .run(())
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
async fn _example() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
let config = RanvierConfig::load()?;
config.init_logging();
// 또는 독립형:
ranvier_core::config::init_logging(&config.logging);
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
fn _example(axon: Axon<(), String, String, ()>) {
let schematic = axon.schematic().clone();
let inspector = Inspector::new(schematic, 3001)
    .with_mode_from_env()          // RANVIER_MODE=dev|prod
    .with_bearer_token_from_env(); // RANVIER_INSPECTOR_PRINCIPALS_FILE (prod), RANVIER_INSPECTOR_TOKEN (dev)
tokio::spawn(async move {
    if let Err(e) = inspector.serve().await {
        tracing::error!(error = %e, "inspector server error");
    }
});
}
}

// docs/manual/ranvier/operations.ko.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
async fn _example(schematic: Schematic) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_inspector::trace_store::InMemoryTraceStore;

let store = InMemoryTraceStore::new(1000);  // 최근 1000개 추적 보관
Inspector::new(schematic, 3001)
    .with_trace_store(Arc::new(store))
    .serve()
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 13
#[rustfmt::skip]
mod b13 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
use std::sync::Arc;
async fn _example(schematic: Schematic) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
use ranvier_inspector::alert::{AlertDispatcher, WebhookAlertHook};

let dispatcher = AlertDispatcher::new()
    .add_hook(WebhookAlertHook::new("https://hooks.slack.com/..."));

Inspector::new(schematic, 3001)
    .with_alert_dispatcher(Arc::new(dispatcher))
    .serve()
    .await?;
Ok(())
}
}

// docs/manual/ranvier/operations.ko.md block 14
#[rustfmt::skip]
mod b14 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier_macros::transition;
#[transition]
async fn business_logic() -> ranvier_core::Outcome<String, String> {
    ranvier_core::Outcome::Next("ok".to_string())
}
use ranvier::prelude::*;
use ranvier_core::config::RanvierConfig;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 계층화된 설정 로드 (파일 + 프로파일 + 환경 변수)
    let config = RanvierConfig::load()?;
    config.init_logging();

    // 운영 가드를 포함한 회로 구성
    let api = Axon::simple::<String>("api")
        .then(AccessLogGuard::new()
            .redact_paths(vec!["/auth/login".into()]))
        .then(CorsGuard::<()>::permissive())
        .then(business_logic);

    // 전체 운영 스택으로 실행
    Ranvier::http()
        .config(&config)                    // 바인드 + 셧다운 + 텔레메트리
        .request_id_layer()                 // x-request-id 전파
        .health_endpoint("/health")         // 기본 헬스 체크
        .readiness_liveness_default()       // /ready + /live
        .get("/api", api)
        .on_start(|| println!("Ranvier 준비 완료"))
        .on_shutdown(|| println!("셧다운 완료"))
        .run(())
        .await?;

    Ok(())
}
}
