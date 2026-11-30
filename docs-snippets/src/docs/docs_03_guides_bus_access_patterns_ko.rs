// Generated from docs/03_guides/bus_access_patterns_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/bus_access_patterns_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Job;
#[derive(Debug)]
enum AppError {}
// Clock은 애플리케이션 타입입니다 (Ranvier 제공 아님).
struct Clock;
impl Clock {
    fn record_start(&self) {}
}

#[transition]
async fn use_runtime_clock(
    state: Job,
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<Job, AppError> {
    // 애플리케이션 하네스가 모든 실행마다 Clock을 삽입하고 그 불변식을 테스트합니다.
    // 사용자 설정이나 요청 인증에는 대신 get()을 사용해야 합니다.
    let clock = bus.require::<Clock>();
    clock.record_start();
    Outcome::Next(state)
}
}

// docs/03_guides/bus_access_patterns_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug)]
enum AppError {}
struct Item { tenant_id: String }
#[transition]
async fn filter_by_tenant(
    state: Vec<Item>,
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<Vec<Item>, AppError> {
    // TenantId는 존재할 수도 있고 없을 수도 있음
    // 없으면 모든 항목 반환 (필터링 없음)
    let filtered = match bus.get_cloned::<TenantId>() {
        Ok(tenant) => state.into_iter()
            .filter(|item| item.tenant_id == tenant.0)
            .collect(),
        Err(_) => state,
    };

    Outcome::Next(filtered)
}
}

// docs/03_guides/bus_access_patterns_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Request;
#[derive(Debug)]
enum AppError { Internal(String) }
struct AppConfig;
#[transition]
async fn load_config(
    state: Request,
    _resources: &(),
    bus: &mut Bus,
) -> Outcome<Request, AppError> {
    // AppConfig가 Bus에 있어야 하지만, 누락 시 명확한 오류가 필요함
    let config = match bus.get::<AppConfig>() {
        Ok(config) => config,
        Err(error) => {
            return Outcome::Fault(AppError::Internal(format!(
                "Config unavailable: {error}"
            )));
        }
    };

    // 설정 사용...
    Outcome::Next(state)
}
}

// docs/03_guides/bus_access_patterns_ko.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct DbPool;
struct AppConfig;
fn setup(db_pool: DbPool, app_config: AppConfig, auth_context: AuthContext) {
let mut bus = Bus::new();

// 데이터베이스 풀
bus.insert(db_pool);

// 애플리케이션 설정
bus.insert(app_config);

// 요청 컨텍스트 (이 실행 Bus에만 삽입)
bus.insert(auth_context);
}
}

// docs/03_guides/bus_access_patterns_ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Request;
struct Response;
#[derive(Debug)]
enum AppError {}
struct AppConfig;
#[transition(bus_allow = [AuthContext, AppConfig])]
async fn handle(
    input: Request,
    bus: &mut Bus,
) -> Outcome<Response, AppError> {
    // 활성 런타임 정책이 T를 거부하면 get()은 Unauthorized를 반환합니다.
    // ...
    todo!()
}
}
