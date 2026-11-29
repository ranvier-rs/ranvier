// Generated from docs/03_guides/use_cases_ko.md by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/use_cases_ko.md:39: same code as docs/03_guides/use_cases.md:40

// docs/03_guides/use_cases_ko.md:71: same code as docs/03_guides/use_cases.md:72

// docs/03_guides/use_cases_ko.md:103: same code as docs/03_guides/use_cases.md:104

// docs/03_guides/use_cases_ko.md:135: same code as docs/03_guides/use_cases.md:136

// docs/03_guides/use_cases_ko.md:165
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, clippy::all)]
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

// docs/03_guides/use_cases_ko.md:196: same code as docs/03_guides/use_cases.md:197
