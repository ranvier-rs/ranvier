// Generated from docs/03_guides/use_cases_ko.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/use_cases_ko.md block 01: same code as docs/03_guides/use_cases.md block 01

// docs/03_guides/use_cases_ko.md block 02: same code as docs/03_guides/use_cases.md block 02

// docs/03_guides/use_cases_ko.md block 03: same code as docs/03_guides/use_cases.md block 03

// docs/03_guides/use_cases_ko.md block 04: same code as docs/03_guides/use_cases.md block 04

// docs/03_guides/use_cases_ko.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct PatientIntake;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: PatientIntake) -> Outcome<PatientIntake, String> { Outcome::Next(input) }
    )*};
}
steps!(check_vitals, classify_severity, route_department);
fn build() {
let triage = Axon::typed::<PatientIntake, String>("triage")
    .then(check_vitals)
    .then(classify_severity)
    .then(route_department);
// Outcome::Branch로 emergency/urgent_care/general_ward 분기
}
}

// docs/03_guides/use_cases_ko.md block 06: same code as docs/03_guides/use_cases.md block 06
