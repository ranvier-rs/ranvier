//! `#[transition(schema)]` metadata reaches the serialized Schematic on every
//! builder path that attaches a `Transition` (M426 U6).
#![cfg(feature = "schema")]

use std::sync::Arc;
use std::time::Duration;

use ranvier_core::__macro_support::schemars;
use ranvier_core::outcome::Outcome;
use ranvier_core::schematic::{Node, Schematic};
use ranvier_core::telemetry::Traced;
use ranvier_core::transition::Transition;
use ranvier_macros::transition;
use ranvier_runtime::{Axon, ParallelStrategy, RetryPolicy};
use serde::{Deserialize, Serialize};

// Input type whose JSON Schema is checked below (a doc comment would become the
// schema `description`). `schemars` comes from the core re-export, so the facade
// needs no extra dependency.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(crate = "ranvier_core::__macro_support::schemars")]
pub struct Order {
    pub id: u64,
    pub note: Option<String>,
}

#[transition(schema)]
async fn check(order: Order) -> Outcome<Order, String> {
    Outcome::next(order)
}

/// Bus type the compensation may read; gives the compensation a Bus policy.
pub struct AuditTrail;

#[transition(schema, bus_allow = [AuditTrail])]
async fn refund(_order: Order) -> Outcome<(), String> {
    Outcome::next(())
}

#[transition]
async fn plain(order: Order) -> Outcome<Order, String> {
    Outcome::next(order)
}

fn order_schema() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Order)).unwrap()
}

/// The single node with this label attached at this line.
fn node<'a>(schematic: &'a Schematic, label: &str, line: Option<u32>) -> &'a Node {
    let found: Vec<&Node> = schematic
        .nodes
        .iter()
        .filter(|n| n.label == label && n.attachment_source.as_ref().map(|s| s.line) == line)
        .collect();
    assert_eq!(
        found.len(),
        1,
        "expected one node {label} at {line:?}, found {}",
        found.len()
    );
    found[0]
}

/// Attachment line of each builder call, recorded next to the call so the
/// test does not depend on how rustfmt wraps the chain.
struct Lines {
    then: u32,
    retry: u32,
    timeout: u32,
    compensated: u32,
    compensate_with: u32,
    parallel: u32,
    traced: u32,
    arc: u32,
}

fn build() -> (Axon<Order, Order, String>, Lines) {
    let axon = Axon::<Order, Order, String>::new("orders");
    let then = line!() + 1;
    let axon = axon.then(check);
    let retry = line!() + 1;
    let axon = axon.then_with_retry(check, RetryPolicy::fixed(1, Duration::from_millis(1)));
    let timeout = line!() + 1;
    let axon = axon.then_with_timeout(check, Duration::from_secs(1), || "timeout".to_string());
    let compensated = line!() + 1;
    let axon = axon.then_compensated(check, refund);
    let compensate_with = line!() + 1;
    let axon = axon.compensate_with(refund);
    let parallel = line!() + 1;
    let axon = axon.parallel(
        vec![Arc::new(check), Arc::new(plain)],
        ParallelStrategy::AllMustSucceed,
    );
    let traced = line!() + 1;
    let axon = axon.then(Traced::new(check, "traced"));
    let arc = line!() + 1;
    let axon = axon.then(Arc::new(check));
    let lines = Lines {
        then,
        retry,
        timeout,
        compensated,
        compensate_with,
        parallel,
        traced,
        arc,
    };
    (axon, lines)
}

fn assert_paths(schematic: &Schematic, at: &Lines) {
    let expected = Some(order_schema());
    let schema_of =
        |label: &str, line: Option<u32>| node(schematic, label, line).input_schema.clone();
    let cases = [
        ("then", "check", Some(at.then), true),
        ("then_with_retry", "check", Some(at.retry), true),
        ("then_with_timeout", "check", Some(at.timeout), true),
        (
            "then_compensated primary",
            "check",
            Some(at.compensated),
            true,
        ),
        (
            "then_compensated compensation",
            "Compensate: refund",
            None,
            true,
        ),
        ("compensate_with", "refund", Some(at.compensate_with), true),
        (
            "parallel branch with schema",
            "check",
            Some(at.parallel),
            true,
        ),
        (
            "parallel branch without schema",
            "plain",
            Some(at.parallel),
            false,
        ),
        ("Traced wrapper", "check", Some(at.traced), true),
        ("Arc wrapper", "check", Some(at.arc), true),
    ];
    for (path, label, line, has_schema) in cases {
        let want = if has_schema { expected.clone() } else { None };
        assert_eq!(schema_of(label, line), want, "{path}");
    }

    // Compensation nodes also carry the compensation's Bus capability.
    for (label, line) in [
        ("Compensate: refund", None),
        ("refund", Some(at.compensate_with)),
    ] {
        assert!(
            node(schematic, label, line).bus_capability.is_some(),
            "{label} should record the compensation Bus capability"
        );
    }
}

#[test]
fn every_transition_path_carries_the_input_schema() {
    let (axon, lines) = build();
    assert_paths(&axon.schematic, &lines);
}

#[test]
fn input_schema_survives_schematic_serialization() {
    let (axon, lines) = build();
    let json = serde_json::to_string(&axon.schematic).unwrap();
    let parsed: Schematic = serde_json::from_str(&json).unwrap();
    assert_paths(&parsed, &lines);
}

#[test]
fn order_schema_snapshot() {
    // Fixed snapshot of the wire value for one representative input type. The
    // shape follows schemars 1.x (pinned by Cargo.lock); a schemars upgrade may
    // change it.
    assert_eq!(
        order_schema(),
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "Order",
            "type": "object",
            "properties": {
                "id": { "type": "integer", "format": "uint64", "minimum": 0 },
                "note": { "type": ["string", "null"] }
            },
            "required": ["id"]
        })
    );
}

#[test]
fn transition_without_schema_reports_none() {
    assert!(plain.input_schema().is_none());
    assert!(check.input_schema().is_some());
}
