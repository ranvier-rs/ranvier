// Generated from docs/03_guides/bus_access_patterns.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/bus_access_patterns.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct Job;
#[derive(Debug)]
enum AppError {}
// Clock is an application type (not part of Ranvier).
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
    // The application harness inserts Clock in every execution and tests that
    // invariant. User configuration and request auth should use get() instead.
    let clock = bus.require::<Clock>();
    clock.record_start();
    Outcome::Next(state)
}
}

// docs/03_guides/bus_access_patterns.md block 02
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
    // TenantId may or may not be present
    // If absent, return all items (no filtering)
    let filtered = match bus.get_cloned::<TenantId>() {
        Ok(tenant) => state.into_iter()
            .filter(|item| item.tenant_id == tenant.0)
            .collect(),
        Err(_) => state,
    };

    Outcome::Next(filtered)
}
}

// docs/03_guides/bus_access_patterns.md block 03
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
    // AppConfig should be in the Bus, but we want a clear error if missing
    let config = match bus.get::<AppConfig>() {
        Ok(config) => config,
        Err(error) => {
            return Outcome::Fault(AppError::Internal(format!(
                "Config unavailable: {error}"
            )));
        }
    };

    // Use config...
    Outcome::Next(state)
}
}

// docs/03_guides/bus_access_patterns.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
struct DbPool;
struct AppConfig;
fn setup(db_pool: DbPool, app_config: AppConfig, auth_context: AuthContext) {
let mut bus = Bus::new();

// Database pool
bus.insert(db_pool);

// Application config
bus.insert(app_config);

// Request context (insert only into this execution Bus)
bus.insert(auth_context);
}
}

// docs/03_guides/bus_access_patterns.md block 05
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
    // get() returns Unauthorized when the active runtime policy rejects T.
    // ...
    todo!()
}
}
