// Generated from docs/03_guides/cookbook_cascade_screening.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_cascade_screening.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CustomerApplication { pub name: String, pub country: String }
#[transition]
async fn sanctions_check(a: CustomerApplication) -> Outcome<CustomerApplication, String> {
    Outcome::Next(a)
}
#[transition]
async fn pep_check(a: CustomerApplication) -> Outcome<CustomerApplication, String> {
    Outcome::Next(a)
}
#[transition]
async fn risk_scoring(a: CustomerApplication) -> Outcome<CustomerApplication, String> {
    Outcome::Next(a)
}
#[transition]
async fn document_verification(a: CustomerApplication) -> Outcome<CustomerApplication, String> {
    Outcome::Next(a)
}
fn _example() {
let screening = Axon::typed::<CustomerApplication, String>("kyc-screening")
    .then(sanctions_check)         // Screen 1: O(1) list lookup
    .then(pep_check)               // Screen 2: O(1) flag check
    .then(risk_scoring)            // Screen 3: O(n) algorithm
    .then(document_verification);  // Screen 4: expensive external API

// Screen order matters: sanctions check is instant, document
// verification calls an external API. Ordering cheapest-first
// avoids unnecessary API calls for sanctioned applicants.
}
}

// docs/03_guides/cookbook_cascade_screening.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CustomerApplication { pub name: String, pub country: String }
#[transition]
async fn sanctions_check(
    applicant: CustomerApplication,
) -> Outcome<CustomerApplication, String> {
    let sanctioned_countries = ["NK", "SY", "IR"];
    if sanctioned_countries.contains(&applicant.country.as_str()) {
        return Outcome::Fault(format!(
            "Screen 1 REJECTED: {} from sanctioned country {}",
            applicant.name, applicant.country
        ));
    }
    Outcome::Next(applicant)
}
}

// docs/03_guides/cookbook_cascade_screening.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ContentSubmission { pub body: String }
#[transition]
async fn spam_filter(c: ContentSubmission) -> Outcome<ContentSubmission, String> {
    Outcome::Next(c)
}
#[transition]
async fn toxicity_classifier(c: ContentSubmission) -> Outcome<ContentSubmission, String> {
    Outcome::Next(c)
}
#[transition]
async fn policy_enforcer(c: ContentSubmission) -> Outcome<ContentSubmission, String> {
    Outcome::Next(c)
}
fn _example() {
let moderation = Axon::typed::<ContentSubmission, String>("content-moderation")
    .then(spam_filter)          // Fast regex/heuristic check
    .then(toxicity_classifier)  // ML model inference
    .then(policy_enforcer);     // Business rule evaluation
}
}

// docs/03_guides/cookbook_cascade_screening.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImportDeclaration { pub hs_code: String }
#[transition]
async fn tariff_classification(d: ImportDeclaration) -> Outcome<ImportDeclaration, String> {
    Outcome::Next(d)
}
#[transition]
async fn restricted_goods_check(d: ImportDeclaration) -> Outcome<ImportDeclaration, String> {
    Outcome::Next(d)
}
#[transition]
async fn valuation_check(d: ImportDeclaration) -> Outcome<ImportDeclaration, String> {
    Outcome::Next(d)
}
#[transition]
async fn origin_verification(d: ImportDeclaration) -> Outcome<ImportDeclaration, String> {
    Outcome::Next(d)
}
fn _example() {
let customs = Axon::typed::<ImportDeclaration, String>("customs-screening")
    .then(tariff_classification)    // Classify goods by HS code
    .then(restricted_goods_check)   // Check against restricted list
    .then(valuation_check)          // Verify declared value
    .then(origin_verification);     // Country of origin rules
}
}

// docs/03_guides/cookbook_cascade_screening.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CustomerApplication { pub name: String, pub country: String }
#[derive(Debug, Clone)]
pub struct ScreenResult { pub screen: &'static str, pub passed: bool, pub timestamp: chrono::DateTime<chrono::Utc> }
async fn check_pep_database(_name: &str) -> bool { false }
#[transition]
async fn pep_check(
    mut applicant: CustomerApplication,
    bus: &mut Bus,
) -> Outcome<CustomerApplication, String> {
    let is_pep = check_pep_database(&applicant.name).await;

    // Log the screen result to Bus for audit trail
    bus.insert(ScreenResult {
        screen: "pep",
        passed: !is_pep,
        timestamp: chrono::Utc::now(),
    });

    if is_pep {
        Outcome::Fault("PEP check: flagged as politically exposed".into())
    } else {
        Outcome::Next(applicant)
    }
}
}
