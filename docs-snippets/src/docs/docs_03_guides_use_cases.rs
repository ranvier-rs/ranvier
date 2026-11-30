// Generated from docs/03_guides/use_cases.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/use_cases.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct OrderRequest;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: OrderRequest) -> Outcome<OrderRequest, String> { Outcome::Next(input) }
    )*};
}
steps!(reserve_inventory, charge_payment, complete_order);
macro_rules! undo {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: OrderRequest) -> Outcome<(), String> { Outcome::Next(()) }
    )*};
}
undo!(release_inventory, refund_payment);
fn build() {
let order = Axon::typed::<OrderRequest, String>("order-saga")
    .with_saga_policy(SagaPolicy::Enabled)
    .then_compensated(reserve_inventory, release_inventory)
    .then_compensated(charge_payment, refund_payment)
    .then(complete_order);
}
}

// docs/03_guides/use_cases.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CustomerApplication;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: CustomerApplication) -> Outcome<CustomerApplication, String> { Outcome::Next(input) }
    )*};
}
steps!(sanctions_check, pep_check, risk_scoring, document_verification);
fn build() {
let screening = Axon::typed::<CustomerApplication, String>("kyc-screening")
    .then(sanctions_check)
    .then(pep_check)
    .then(risk_scoring)
    .then(document_verification);
}
}

// docs/03_guides/use_cases.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct UserQuery;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: UserQuery) -> Outcome<UserQuery, String> { Outcome::Next(input) }
    )*};
}
steps!(classify_intent, select_tool, execute_tool, format_response);
fn build() {
let pipeline = Axon::typed::<UserQuery, String>("agent-pipeline")
    .then(classify_intent)
    .then(select_tool)
    .then(execute_tool)
    .then(format_response);
}
}

// docs/03_guides/use_cases.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SensorReading;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: SensorReading) -> Outcome<SensorReading, String> { Outcome::Next(input) }
    )*};
}
steps!(normalize_reading, detect_anomalies, decide_action);
fn build() {
let iot = Axon::typed::<SensorReading, String>("iot-decision")
    .then(normalize_reading)
    .then(detect_anomalies)
    .then(decide_action);
}
}

// docs/03_guides/use_cases.md block 05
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
// Outcome::Branch routes to emergency/urgent_care/general_ward
}
}

// docs/03_guides/use_cases.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Applicant;
macro_rules! steps {
    ($($name:ident),*) => {$(
        #[transition]
        async fn $name(input: Applicant) -> Outcome<Applicant, String> { Outcome::Next(input) }
    )*};
}
steps!(age_rule, income_rule, residency_rule, benefit_cap_rule);
fn build() {
let eligibility = Axon::typed::<Applicant, String>("benefits-check")
    .then(age_rule)
    .then(income_rule)
    .then(residency_rule)
    .then(benefit_cap_rule);
}
}
