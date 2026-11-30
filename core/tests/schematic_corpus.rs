//! Runs the shared Schematic boundary corpus (`tests/fixtures/schematic-corpus`)
//! through `validate_schematic_json` and pins `valid-current.json` to the
//! serializer, so the corpus cannot drift from the producer.
//!
//! Set `RANVIER_SCHEMATIC_CORPUS_REGEN=1` to rewrite `valid-current.json` from
//! the serializer instead of comparing.

use ranvier_core::metadata::StepMetadata;
use ranvier_core::schematic::{
    Edge, EdgeType, MAX_SCHEMATIC_BYTES, Node, NodeKind, Position, SCHEMA_VERSION, Schematic,
    SourceLocation, validate_schematic_json,
};
use serde_json::Value;
use std::path::PathBuf;

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/schematic-corpus")
}

fn read(name: &str) -> Vec<u8> {
    let path = corpus_dir().join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

/// Bytes of one manifest case: a file, or `base` padded with spaces to `pad_to_bytes`.
fn case_bytes(case: &Value) -> Vec<u8> {
    if let Some(file) = case["file"].as_str() {
        return read(file);
    }
    let base = case["base"].as_str().expect("case has `file` or `base`");
    let target = case["pad_to_bytes"]
        .as_u64()
        .expect("`base` needs `pad_to_bytes`") as usize;
    let mut bytes = read(base);
    assert!(bytes.len() <= target, "base is longer than pad_to_bytes");
    bytes.resize(target, b' ');
    bytes
}

#[test]
fn corpus_verdicts_match_manifest() {
    let manifest: Value = serde_json::from_slice(&read("corpus.json")).expect("corpus.json");
    assert_eq!(
        manifest["max_bytes"].as_u64(),
        Some(MAX_SCHEMATIC_BYTES as u64)
    );
    let classes: Vec<&str> = manifest["classes"]
        .as_array()
        .expect("classes")
        .iter()
        .map(|class| class.as_str().expect("class string"))
        .collect();

    let cases = manifest["cases"].as_array().expect("cases");
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for case in cases {
        let id = case["id"].as_str().expect("case id");
        let result = validate_schematic_json(&case_bytes(case));
        match (case["expect"].as_str(), &result) {
            (Some("accept"), Ok(_)) => {}
            (Some("reject"), Err(error)) => {
                let expected = case["class"].as_str().expect("reject case needs a class");
                assert!(
                    classes.contains(&expected),
                    "{id}: unknown class {expected}"
                );
                if error.class() != expected {
                    failures.push(format!("{id}: expected {expected}, got {error}"));
                }
            }
            (expect, _) => failures.push(format!(
                "{id}: expected {expect:?}, got {:?}",
                result.as_ref().map(|_| "accept").map_err(|e| e.to_string())
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "corpus mismatches:\n{}",
        failures.join("\n")
    );
}

fn metadata(n: u8, label: &str) -> StepMetadata {
    StepMetadata {
        id: uuid::Uuid::from_bytes([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, n]),
        label: label.to_string(),
        description: None,
        inputs: Vec::new(),
        outputs: Vec::new(),
    }
}

fn node(id: &str, kind: NodeKind, label: &str, types: (&str, &str), n: u8) -> Node {
    Node {
        id: id.to_string(),
        kind,
        label: label.to_string(),
        description: None,
        input_type: types.0.to_string(),
        output_type: types.1.to_string(),
        resource_type: "()".to_string(),
        metadata: metadata(n, label),
        bus_capability: None,
        definition_source: None,
        attachment_source: None,
        position: None,
        compensation_node_id: None,
        input_schema: None,
        output_schema: None,
        item_type: None,
        terminal: None,
    }
}

fn edge(from: &str, to: &str, kind: EdgeType, label: Option<&str>) -> Edge {
    Edge {
        from: from.to_string(),
        to: to.to_string(),
        kind,
        label: label.map(str::to_string),
    }
}

/// The document `valid-current.json` must equal: a small Axon-shaped graph
/// (ingress, transition, branch, egress) written by the current serializer.
fn current_schematic() -> Schematic {
    let mut ingress = node(
        "ingress",
        NodeKind::Ingress,
        "CorpusCurrent",
        ("void", "()"),
        1,
    );
    ingress.attachment_source = Some(SourceLocation::new("src/main.rs", 10));
    ingress.position = Some(Position { x: 0.0, y: 120.0 });

    let mut validate = node(
        "validate",
        NodeKind::Atom,
        "ValidateOrder",
        ("()", "Order"),
        2,
    );
    validate.definition_source = Some(SourceLocation::new("src/steps.rs", 18));
    validate.attachment_source = Some(SourceLocation::new("src/main.rs", 11));
    validate.position = Some(Position {
        x: 200.5,
        y: -40.25,
    });

    let mut rejected = node(
        "rejected",
        NodeKind::Synapse,
        "Rejected",
        ("Order", "Order"),
        3,
    );
    rejected.attachment_source = Some(SourceLocation::new("src/main.rs", 12));

    let mut respond = node(
        "respond",
        NodeKind::Egress,
        "Respond",
        ("Order", "String"),
        4,
    );
    respond.terminal = Some(true);

    let mut schematic = Schematic::with_id("CorpusCurrent", "corpus-current");
    schematic.generated_at = None;
    schematic.nodes = vec![ingress, validate, rejected, respond];
    schematic.edges = vec![
        edge("ingress", "validate", EdgeType::Linear, Some("Next")),
        edge(
            "validate",
            "rejected",
            EdgeType::Branch("rejected".to_string()),
            Some("Branch"),
        ),
        edge("validate", "respond", EdgeType::Linear, None),
    ];
    schematic
}

#[test]
fn valid_current_fixture_matches_serializer() {
    let schematic = current_schematic();
    assert_eq!(schematic.schema_version, SCHEMA_VERSION);
    let produced = serde_json::to_string_pretty(&schematic).expect("serialize") + "\n";

    if std::env::var_os("RANVIER_SCHEMATIC_CORPUS_REGEN").is_some() {
        std::fs::write(corpus_dir().join("valid-current.json"), &produced).expect("write fixture");
        return;
    }

    // Compare as JSON values so a CRLF checkout does not fail the test.
    let fixture: Value = serde_json::from_slice(&read("valid-current.json")).expect("fixture");
    let produced: Value = serde_json::from_str(&produced).expect("produced");
    assert_eq!(
        fixture, produced,
        "valid-current.json drifted from the serializer; rerun with RANVIER_SCHEMATIC_CORPUS_REGEN=1"
    );
}

#[test]
fn validated_document_round_trips() {
    let schematic = validate_schematic_json(&read("valid-subgraph.json")).expect("accept");
    let nested = schematic
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Subgraph(nested) => Some(nested),
            _ => None,
        })
        .expect("subgraph node");
    assert_eq!(nested.nodes.len(), 2);
}
