// Generated from docs/03_guides/cookbook_reconciliation.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/cookbook_reconciliation.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceRecord {
    pub id: String,
    pub reference: String,
    pub amount: rust_decimal::Decimal,
    pub date: time::Date,
    pub description: String,
    pub source: String,  // "internal" or "external"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchResult {
    pub internal: SourceRecord,
    pub external: Option<SourceRecord>,
    pub score: f64,           // 0.0 - 1.0
    pub classification: MatchClassification,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum MatchClassification {
    Matched,
    Unmatched,
    Ambiguous,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconciliationReport {
    pub total_internal: usize,
    pub total_external: usize,
    pub matched: usize,
    pub unmatched: usize,
    pub ambiguous: usize,
    pub total_amount_diff: rust_decimal::Decimal,
    pub results: Vec<MatchResult>,
}
}

// docs/03_guides/cookbook_reconciliation.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
fn exact_match(internal: &SourceRecord, external: &SourceRecord) -> f64 {
    if internal.reference == external.reference {
        1.0
    } else {
        0.0
    }
}
}

// docs/03_guides/cookbook_reconciliation.md block 03
#[rustfmt::skip]
mod b03 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
use strsim::{jaro_winkler, normalized_levenshtein};

fn fuzzy_reference_match(internal: &SourceRecord, external: &SourceRecord) -> f64 {
    let jw = jaro_winkler(&internal.reference, &external.reference);
    let lev = normalized_levenshtein(&internal.reference, &external.reference);
    // Average of both metrics
    (jw + lev) / 2.0
}
}

// docs/03_guides/cookbook_reconciliation.md block 04
#[rustfmt::skip]
mod b04 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

fn amount_match(internal: &SourceRecord, external: &SourceRecord) -> f64 {
    let diff = (internal.amount - external.amount).abs();
    let tolerance = Decimal::new(1, 2); // $0.01 tolerance

    if diff <= tolerance {
        1.0
    } else if diff <= Decimal::ONE {
        // Partial match for small differences
        1.0 - (diff / Decimal::ONE).to_f64().unwrap_or(1.0)
    } else {
        0.0
    }
}
}

// docs/03_guides/cookbook_reconciliation.md block 05
#[rustfmt::skip]
mod b05 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
fn date_match(internal: &SourceRecord, external: &SourceRecord) -> f64 {
    let diff = (internal.date - external.date).whole_days().abs();
    match diff {
        0 => 1.0,
        1 => 0.9,
        2 => 0.7,
        3..=7 => 0.3,
        _ => 0.0,
    }
}
}

// docs/03_guides/cookbook_reconciliation.md block 06
#[rustfmt::skip]
mod b06 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
fn fuzzy_reference_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn amount_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn date_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
#[derive(Debug, Clone)]
pub struct MatchWeights {
    pub reference: f64,   // 0.0 - 1.0
    pub amount: f64,
    pub date: f64,
    pub description: f64,
}

impl Default for MatchWeights {
    fn default() -> Self {
        Self {
            reference: 0.40,
            amount: 0.30,
            date: 0.20,
            description: 0.10,
        }
    }
}

fn composite_score(
    internal: &SourceRecord,
    external: &SourceRecord,
    weights: &MatchWeights,
) -> f64 {
    let ref_score = fuzzy_reference_match(internal, external);
    let amt_score = amount_match(internal, external);
    let date_score = date_match(internal, external);
    let desc_score = strsim::jaro_winkler(&internal.description, &external.description);

    ref_score * weights.reference
        + amt_score * weights.amount
        + date_score * weights.date
        + desc_score * weights.description
}
}

// docs/03_guides/cookbook_reconciliation.md block 07
#[rustfmt::skip]
mod b07 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
fn composite_score(internal: &SourceRecord, external: &SourceRecord, weights: &MatchWeights) -> f64 { todo!() }
impl Default for MatchWeights { fn default() -> Self { todo!() } }
use async_trait::async_trait;
use ranvier_core::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconciliationInput {
    pub internal: Vec<SourceRecord>,
    pub external: Vec<SourceRecord>,
}

/// Bus type: matching configuration.
#[derive(Debug, Clone)]
pub struct ReconciliationConfig {
    pub weights: MatchWeights,
    pub match_threshold: f64,      // >= this = Matched (default: 0.85)
    pub ambiguous_threshold: f64,  // >= this but < match = Ambiguous (default: 0.60)
}

impl Default for ReconciliationConfig {
    fn default() -> Self {
        Self {
            weights: MatchWeights::default(),
            match_threshold: 0.85,
            ambiguous_threshold: 0.60,
        }
    }
}

#[derive(Clone)]
pub struct ReconcileTransition;

#[async_trait]
impl Transition<ReconciliationInput, ReconciliationReport> for ReconcileTransition {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: ReconciliationInput,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<ReconciliationReport, Self::Error> {
        let config = bus.get_cloned::<ReconciliationConfig>()
            .unwrap_or_default();

        let mut results = Vec::new();
        let mut used_external: std::collections::HashSet<String> = std::collections::HashSet::new();

        for internal in &input.internal {
            let mut best_match: Option<(&SourceRecord, f64)> = None;

            for external in &input.external {
                if used_external.contains(&external.id) {
                    continue;
                }

                let score = composite_score(internal, external, &config.weights);

                if let Some((_, best_score)) = best_match {
                    if score > best_score {
                        best_match = Some((external, score));
                    }
                } else if score > 0.0 {
                    best_match = Some((external, score));
                }
            }

            let (external, score, classification, reason) = match best_match {
                Some((ext, score)) if score >= config.match_threshold => {
                    used_external.insert(ext.id.clone());
                    (
                        Some(ext.clone()),
                        score,
                        MatchClassification::Matched,
                        format!("score {:.2} >= threshold {:.2}", score, config.match_threshold),
                    )
                }
                Some((ext, score)) if score >= config.ambiguous_threshold => {
                    (
                        Some(ext.clone()),
                        score,
                        MatchClassification::Ambiguous,
                        format!(
                            "score {:.2} between {:.2} and {:.2}",
                            score, config.ambiguous_threshold, config.match_threshold
                        ),
                    )
                }
                _ => (
                    None,
                    0.0,
                    MatchClassification::Unmatched,
                    "no match found above ambiguous threshold".into(),
                ),
            };

            results.push(MatchResult {
                internal: internal.clone(),
                external,
                score,
                classification,
                reason,
            });
        }

        let matched = results.iter().filter(|r| r.classification == MatchClassification::Matched).count();
        let unmatched = results.iter().filter(|r| r.classification == MatchClassification::Unmatched).count();
        let ambiguous = results.iter().filter(|r| r.classification == MatchClassification::Ambiguous).count();

        let total_amount_diff: rust_decimal::Decimal = results.iter()
            .filter_map(|r| {
                r.external.as_ref().map(|ext| (r.internal.amount - ext.amount).abs())
            })
            .sum();

        Outcome::next(ReconciliationReport {
            total_internal: input.internal.len(),
            total_external: input.external.len(),
            matched,
            unmatched,
            ambiguous,
            total_amount_diff,
            results,
        })
    }
}
}

// docs/03_guides/cookbook_reconciliation.md block 08
#[rustfmt::skip]
mod b08 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationInput { pub internal: Vec<SourceRecord>, pub external: Vec<SourceRecord> }
#[derive(Clone)] pub struct ReconcileTransition;
#[async_trait]
impl Transition<ReconciliationInput, ReconciliationReport> for ReconcileTransition {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationInput, _r: &(), bus: &mut Bus) -> Outcome<ReconciliationReport, String> { todo!() }
}
fn _example() {
use ranvier_runtime::Axon;

let recon_pipeline = Axon::typed::<ReconciliationInput, String>("reconcile")
    .then(ReconcileTransition)
    .then_fn("classify-outcome", |report, _bus| {
        if report.unmatched == 0 && report.ambiguous == 0 {
            // All matched — success
            Outcome::next(report)
        } else if report.unmatched > 0 {
            // Has unmatched records — needs investigation
            Outcome::fault(format!(
                "reconciliation incomplete: {} unmatched, {} ambiguous",
                report.unmatched, report.ambiguous
            ))
        } else {
            // Only ambiguous — manual review needed
            Outcome::next(report)
        }
    });
}
}

// docs/03_guides/cookbook_reconciliation.md block 09
#[rustfmt::skip]
mod b09 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(Clone)]
pub struct GenerateJsonReport;

#[async_trait]
impl Transition<ReconciliationReport, String> for GenerateJsonReport {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        report: ReconciliationReport,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<String, Self::Error> {
        let json = try_outcome!(serde_json::to_string_pretty(&report));
        Outcome::next(json)
    }
}

#[derive(Clone)]
pub struct GenerateCsvReport;

#[async_trait]
impl Transition<ReconciliationReport, String> for GenerateCsvReport {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        report: ReconciliationReport,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<String, Self::Error> {
        let mut csv = String::from(
            "internal_id,internal_ref,internal_amount,external_id,external_ref,external_amount,score,classification,reason\n"
        );

        for result in &report.results {
            let (ext_id, ext_ref, ext_amount) = match &result.external {
                Some(ext) => (ext.id.as_str(), ext.reference.as_str(), ext.amount.to_string()),
                None => ("", "", "".to_string()),
            };

            csv.push_str(&format!(
                "{},{},{},{},{},{},{:.2},{:?},{}\n",
                result.internal.id,
                result.internal.reference,
                result.internal.amount,
                ext_id,
                ext_ref,
                ext_amount,
                result.score,
                result.classification,
                result.reason.replace(',', ";"),
            ));
        }

        Outcome::next(csv)
    }
}
}

// docs/03_guides/cookbook_reconciliation.md block 10
#[rustfmt::skip]
mod b10 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationInput { pub internal: Vec<SourceRecord>, pub external: Vec<SourceRecord> }
#[derive(Clone)] pub struct ReconcileTransition;
#[async_trait]
impl Transition<ReconciliationInput, ReconciliationReport> for ReconcileTransition {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationInput, _r: &(), bus: &mut Bus) -> Outcome<ReconciliationReport, String> { todo!() }
}
#[derive(Clone)] pub struct TenantContext { pub tenant_id: String }
fn _example() {
use ranvier_audit::{AuditEvent, AuditLogger, InMemoryAuditSink};

#[transition]
async fn audit_results(
    report: ReconciliationReport,
    bus: &mut Bus,
) -> Outcome<ReconciliationReport, String> {
    if let Ok(audit) = bus.get_cloned::<AuditLogger<InMemoryAuditSink>>() {
        let actor = bus.get_cloned::<TenantContext>()
            .map(|t| t.tenant_id)
            .unwrap_or_else(|_| "system".into());

        // Record summary
        let mut events = vec![AuditEvent::new(
            uuid::Uuid::new_v4().to_string(),
            actor,
            "reconciliation.completed".into(),
            format!(
                "matched={}, unmatched={}, ambiguous={}, amount_diff={}",
                report.matched, report.unmatched, report.ambiguous, report.total_amount_diff
            ),
        )];

        // Record each unmatched/ambiguous for investigation trail
        for result in &report.results {
            if result.classification != MatchClassification::Matched {
                events.push(AuditEvent::new(
                    uuid::Uuid::new_v4().to_string(),
                    "system".into(),
                    format!("reconciliation.{:?}", result.classification).to_lowercase(),
                    format!(
                        "internal={}, score={:.2}, reason={}",
                        result.internal.id, result.score, result.reason
                    ),
                ));
            }
        }

        for event in events {
            if let Err(e) = audit.log(event).await {
                return Outcome::fault(format!("reconciliation audit record failed: {e}"));
            }
        }
    }

    Outcome::next(report)
}

let audited_recon = Axon::typed::<ReconciliationInput, String>("audited-recon")
    .then(ReconcileTransition)
    .then(audit_results);
}
}

// docs/03_guides/cookbook_reconciliation.md block 11
#[rustfmt::skip]
mod b11 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationInput { pub internal: Vec<SourceRecord>, pub external: Vec<SourceRecord> }
#[derive(Clone)] pub struct ReconcileTransition;
#[async_trait]
impl Transition<ReconciliationInput, ReconciliationReport> for ReconcileTransition {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationInput, _r: &(), bus: &mut Bus) -> Outcome<ReconciliationReport, String> { todo!() }
}
#[derive(Clone)] pub struct GenerateJsonReport;
#[async_trait]
impl Transition<ReconciliationReport, String> for GenerateJsonReport {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationReport, _r: &(), bus: &mut Bus) -> Outcome<String, String> { todo!() }
}
#[derive(Clone)] pub struct GenerateCsvReport;
#[async_trait]
impl Transition<ReconciliationReport, String> for GenerateCsvReport {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationReport, _r: &(), bus: &mut Bus) -> Outcome<String, String> { todo!() }
}
use ranvier_http::prelude::*;
use ranvier_guard::prelude::*;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    Ranvier::http()
        .bind("0.0.0.0:8080")
        .guard(RequestIdGuard::<()>::new())
        .guard(AccessLogGuard::<()>::new())
        .guard(AuthGuard::<()>::bearer(vec![
            std::env::var("API_TOKEN")?,
        ]))
        .post_json("/api/reconcile", recon_pipeline())
        .post_json("/api/reconcile/csv", recon_csv_pipeline())
        .run(())
        .await?;

    Ok(())
}

fn recon_pipeline() -> Axon<ReconciliationInput, String, String, ()> {
    Axon::typed::<ReconciliationInput, String>("reconcile")
        .then(ReconcileTransition)
        .then(GenerateJsonReport)
}

fn recon_csv_pipeline() -> Axon<ReconciliationInput, String, String, ()> {
    Axon::typed::<ReconciliationInput, String>("reconcile-csv")
        .then(ReconcileTransition)
        .then(GenerateCsvReport)
}
}

// docs/03_guides/cookbook_reconciliation.md block 12
#[rustfmt::skip]
mod b12 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SourceRecord { pub id: String, pub reference: String, pub amount: rust_decimal::Decimal, pub date: time::Date, pub description: String, pub source: String }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MatchResult { pub internal: SourceRecord, pub external: Option<SourceRecord>, pub score: f64, pub classification: MatchClassification, pub reason: String }
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum MatchClassification { Matched, Unmatched, Ambiguous }
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationReport { pub total_internal: usize, pub total_external: usize, pub matched: usize, pub unmatched: usize, pub ambiguous: usize, pub total_amount_diff: rust_decimal::Decimal, pub results: Vec<MatchResult> }
#[derive(Debug, Clone)] pub struct MatchWeights { pub reference: f64, pub amount: f64, pub date: f64, pub description: f64 }
use async_trait::async_trait;
use ranvier::prelude::*;
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ReconciliationInput { pub internal: Vec<SourceRecord>, pub external: Vec<SourceRecord> }
#[derive(Clone)] pub struct ReconcileTransition;
#[async_trait]
impl Transition<ReconciliationInput, ReconciliationReport> for ReconcileTransition {
    type Error = String;
    type Resources = ();
    async fn run(&self, input: ReconciliationInput, _r: &(), bus: &mut Bus) -> Outcome<ReconciliationReport, String> { todo!() }
}
fn exact_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn fuzzy_reference_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn amount_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn date_match(internal: &SourceRecord, external: &SourceRecord) -> f64 { todo!() }
fn composite_score(internal: &SourceRecord, external: &SourceRecord, weights: &MatchWeights) -> f64 { todo!() }
impl Default for MatchWeights { fn default() -> Self { todo!() } }
#[derive(Debug, Clone, Default)] pub struct ReconciliationConfig;
#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::Decimal;

    fn sample_internal() -> Vec<SourceRecord> {
        vec![
            SourceRecord {
                id: "INT-001".into(),
                reference: "INV-2026-001".into(),
                amount: Decimal::new(10000, 2),
                date: time::Date::from_calendar_date(2026, time::Month::March, 1).unwrap(),
                description: "Monthly subscription".into(),
                source: "internal".into(),
            },
            SourceRecord {
                id: "INT-002".into(),
                reference: "INV-2026-002".into(),
                amount: Decimal::new(25050, 2),
                date: time::Date::from_calendar_date(2026, time::Month::March, 5).unwrap(),
                description: "Enterprise upgrade".into(),
                source: "internal".into(),
            },
        ]
    }

    fn sample_external() -> Vec<SourceRecord> {
        vec![
            SourceRecord {
                id: "EXT-001".into(),
                reference: "INV-2026-001".into(),
                amount: Decimal::new(10000, 2),
                date: time::Date::from_calendar_date(2026, time::Month::March, 1).unwrap(),
                description: "Monthly subscription payment".into(),
                source: "external".into(),
            },
            // Slightly different reference for fuzzy matching test
            SourceRecord {
                id: "EXT-002".into(),
                reference: "INV-2026-02".into(),  // missing trailing 0
                amount: Decimal::new(25050, 2),
                date: time::Date::from_calendar_date(2026, time::Month::March, 6).unwrap(),  // 1 day off
                description: "Enterprise upgrade".into(),
                source: "external".into(),
            },
        ]
    }

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn test_exact_match() {
        let internal = &sample_internal()[0];
        let external = &sample_external()[0];
        assert_eq!(exact_match(internal, external), 1.0);
    }

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn test_fuzzy_match() {
        let internal = &sample_internal()[1];
        let external = &sample_external()[1];
        let score = fuzzy_reference_match(internal, external);
        assert!(score > 0.8);  // similar but not identical
        assert!(score < 1.0);
    }

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn test_amount_match_exact() {
        let internal = &sample_internal()[0];
        let external = &sample_external()[0];
        assert_eq!(amount_match(internal, external), 1.0);
    }

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn test_composite_score() {
        let internal = &sample_internal()[0];
        let external = &sample_external()[0];
        let weights = MatchWeights::default();
        let score = composite_score(internal, external, &weights);
        assert!(score > 0.9);  // near-perfect match
    }

    #[tokio::test] #[ignore = "docs-snippets: compile-only"]
    async fn test_reconciliation() {
        let input = ReconciliationInput {
            internal: sample_internal(),
            external: sample_external(),
        };

        let mut bus = Bus::new();
        bus.insert(ReconciliationConfig::default());

        let transition = ReconcileTransition;
        let result = transition.run(input, &(), &mut bus).await;

        match result {
            Outcome::Next(report) => {
                assert_eq!(report.total_internal, 2);
                assert_eq!(report.total_external, 2);
                assert!(report.matched >= 1);  // at least exact match
            }
            _ => panic!("reconciliation should succeed"),
        }
    }

    #[test] #[ignore = "docs-snippets: compile-only"]
    fn test_date_match() {
        let d1 = SourceRecord {
            date: time::Date::from_calendar_date(2026, time::Month::March, 1).unwrap(),
            ..sample_internal()[0].clone()
        };
        let d2 = SourceRecord {
            date: time::Date::from_calendar_date(2026, time::Month::March, 1).unwrap(),
            ..sample_external()[0].clone()
        };
        assert_eq!(date_match(&d1, &d2), 1.0);

        let d3 = SourceRecord {
            date: time::Date::from_calendar_date(2026, time::Month::March, 2).unwrap(),
            ..sample_external()[0].clone()
        };
        assert_eq!(date_match(&d1, &d3), 0.9);
    }
}
}
