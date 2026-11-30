// Generated from docs/03_guides/performance_tuning_guide_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/performance_tuning_guide_ko.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone)]
struct DbPool;
struct Input;
struct Output;
struct Res;
#[derive(Debug)]
struct Error;
async fn do_query(db: &DbPool) {}
async fn do_another_query(db: &DbPool) {}
struct MyStep;
impl MyStep {
// ❌ 나쁜 예 — 다중 조회
async fn handle_bad(&self, input: Input, _: &Res, bus: &mut Bus) -> Outcome<Output, Error> {
    let db = bus.get_cloned::<DbPool>().unwrap();
    do_query(&db).await;
    let db = bus.get_cloned::<DbPool>().unwrap(); // 불필요한 조회
    do_another_query(&db).await;
    // ...
    todo!()
}

// ✅ 좋은 예 — 단일 조회, 참조 재사용
async fn handle_good(&self, input: Input, _: &Res, bus: &mut Bus) -> Outcome<Output, Error> {
    let db = bus.get_cloned::<DbPool>().unwrap();
    do_query(&db).await;
    do_another_query(&db).await;
    // ...
    todo!()
}
}
}

// docs/03_guides/performance_tuning_guide_ko.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use async_trait::async_trait;
use ranvier::prelude::*;
struct DbPool;
struct Config;
struct Input;
struct Output;
#[derive(Debug)]
struct Error;
struct MyStep;
// Res 튜플을 통해 전달된 리소스는 오버헤드가 없음 — HashMap 조회 없음
#[async_trait]
impl Transition<Input, Output> for MyStep {
    type Error = Error;
    type Resources = (DbPool, Config);

    async fn run(&self, input: Input, resources: &Self::Resources, bus: &mut Bus) -> Outcome<Output, Error> {
        let (db, config) = resources;
        // db와 config에 직접 접근 — Bus 조회 불필요
        todo!()
    }
}
}

// docs/03_guides/performance_tuning_guide_ko.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(serde::Serialize, serde::Deserialize)]
struct Request;
macro_rules! step {
    ($($name:ident),*) => {$(
        #[derive(Clone)]
        struct $name;
        #[async_trait::async_trait]
        impl Transition<Request, Request> for $name {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: Request, _: &(), _: &mut Bus) -> Outcome<Request, String> {
                Outcome::Next(input)
            }
        }
    )*};
}
step!(Validate, Process, Respond, LogEntry, AuditTrail, LogExit);
fn build() {
// ✅ 좋은 예 — 일반적인 경우에 최소한의 단계
let axon = Axon::new("fast-path")
    .then(Validate)      // 빠른 검사
    .then(Process)       // 메인 로직
    .then(Respond);      // 직렬화

// ❌ 피해야 할 예 — 핫 경로에 불필요한 단계
let axon = Axon::new("slow-path")
    .then(LogEntry)      // 미들웨어로 이동
    .then(Validate)
    .then(AuditTrail)    // 비동기 후처리로 이동
    .then(Process)
    .then(LogExit)       // 미들웨어로 이동
    .then(Respond);
}
}
