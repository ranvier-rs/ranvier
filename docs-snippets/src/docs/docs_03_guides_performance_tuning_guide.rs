// Generated from docs/03_guides/performance_tuning_guide.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/performance_tuning_guide.md block 01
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
// ❌ Bad — multiple lookups
async fn handle_bad(&self, input: Input, _: &Res, bus: &mut Bus) -> Outcome<Output, Error> {
    let db = bus.get_cloned::<DbPool>().unwrap();
    do_query(&db).await;
    let db = bus.get_cloned::<DbPool>().unwrap(); // redundant lookup
    do_another_query(&db).await;
    // ...
    todo!()
}

// ✅ Good — single lookup, reuse reference
async fn handle_good(&self, input: Input, _: &Res, bus: &mut Bus) -> Outcome<Output, Error> {
    let db = bus.get_cloned::<DbPool>().unwrap();
    do_query(&db).await;
    do_another_query(&db).await;
    // ...
    todo!()
}
}
}

// docs/03_guides/performance_tuning_guide.md block 02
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
// Resources passed via Res tuple have zero overhead — no HashMap lookup
#[async_trait]
impl Transition<Input, Output> for MyStep {
    type Error = Error;
    type Resources = (DbPool, Config);

    async fn run(&self, input: Input, resources: &Self::Resources, bus: &mut Bus) -> Outcome<Output, Error> {
        let (db, config) = resources;
        // db and config accessed directly — no Bus lookup needed
        todo!()
    }
}
}

// docs/03_guides/performance_tuning_guide.md block 03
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
// ✅ Good — common case has minimal steps
let axon = Axon::new("fast-path")
    .then(Validate)      // fast check
    .then(Process)       // main logic
    .then(Respond);      // serialize

// ❌ Avoid — unnecessary steps in hot path
let axon = Axon::new("slow-path")
    .then(LogEntry)      // move to middleware
    .then(Validate)
    .then(AuditTrail)    // move to async post-processing
    .then(Process)
    .then(LogExit)       // move to middleware
    .then(Respond);
}
}
