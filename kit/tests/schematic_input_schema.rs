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

#[transition(schema)]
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

fn build() -> (Axon<Order, Order, String>, u32) {
    let base = line!() + 1;
    let axon = Axon::<Order, Order, String>::new("orders")
        .then(check)
        .then_with_retry(check, RetryPolicy::fixed(1, Duration::from_millis(1)))
        .then_with_timeout(check, Duration::from_secs(1), || "timeout".to_string())
        .then_compensated(check, refund)
        .compensate_with(refund)
        .parallel(
            vec![Arc::new(check), Arc::new(plain)],
            ParallelStrategy::AllMustSucceed,
        )
        .then(Traced::new(check, "traced"))
        .then(Arc::new(check));
    (axon, base)
}

fn assert_paths(schematic: &Schematic, base: u32) {
    let expected = order_schema();
    let schema_of =
        |label: &str, line: Option<u32>| node(schematic, label, line).input_schema.clone();

    assert_eq!(
        schema_of("check", Some(base + 1)),
        Some(expected.clone()),
        "then"
    );
    assert_eq!(
        schema_of("check", Some(base + 2)),
        Some(expected.clone()),
        "then_with_retry"
    );
    assert_eq!(
        schema_of("check", Some(base + 3)),
        Some(expected.clone()),
        "then_with_timeout"
    );
    assert_eq!(
        schema_of("check", Some(base + 4)),
        Some(expected.clone()),
        "then_compensated primary"
    );
    assert_eq!(
        schema_of("Compensate: refund", None),
        Some(expected.clone()),
        "then_compensated compensation"
    );
    assert_eq!(
        schema_of("refund", Some(base + 5)),
        Some(expected.clone()),
        "compensate_with"
    );
    assert_eq!(
        schema_of("check", Some(base + 6)),
        Some(expected.clone()),
        "parallel branch with schema"
    );
    assert_eq!(
        schema_of("plain", Some(base + 6)),
        None,
        "parallel branch without schema"
    );
    assert_eq!(
        schema_of("check", Some(base + 7)),
        Some(expected.clone()),
        "Traced wrapper"
    );
    assert_eq!(
        schema_of("check", Some(base + 8)),
        Some(expected),
        "Arc wrapper"
    );
}

#[test]
fn every_transition_path_carries_the_input_schema() {
    let (axon, base) = build();
    assert_paths(&axon.schematic, base);
}

#[test]
fn input_schema_survives_schematic_serialization() {
    let (axon, base) = build();
    let json = serde_json::to_string(&axon.schematic).unwrap();
    let parsed: Schematic = serde_json::from_str(&json).unwrap();
    assert_paths(&parsed, base);
}

#[test]
fn order_schema_snapshot() {
    // Fixed snapshot of the wire value for one representative input type.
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
