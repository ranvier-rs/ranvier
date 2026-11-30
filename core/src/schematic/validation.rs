//! Boundary validation for Schematic JSON documents read from outside the
//! process (files, the Inspector `/schematic` endpoint, CLI output).
//!
//! Every supported Schematic consumer applies the same checks in the same
//! order and reports the same error class, so a document is accepted or
//! rejected identically everywhere. The shared corpus in
//! `core/tests/fixtures/schematic-corpus/` pins the verdicts; the TypeScript
//! mirror lives in `shared/circuit-core/src/validate.ts` (VSCode) and
//! `studio-server/frontend/src/lib/schematic-validate.ts` (Studio Server).
//!
//! Checks, in order (decision D-M428-3: structural checks regardless of size,
//! no node or edge count limit, one body-size cap):
//!
//! 1. `too-large`: the body is longer than [`MAX_SCHEMATIC_BYTES`].
//! 2. `malformed`: not UTF-8 JSON, or the root is not an object.
//! 3. `unsupported-version`: `schema_version` is missing (legacy 1.0), not a
//!    string, unparsable, or of a major other than [`SCHEMA_VERSION`]'s
//!    (see [`is_supported_schema_version`]). Checked before the structure, so a
//!    document of an unknown major is never judged by this major's rules.
//! 4. `malformed`: `nodes`/`edges` are not arrays, a node has no string `id`
//!    or no known `kind`, or an edge has no string `from`/`to` or no known
//!    `kind`. Known kinds are those of this major: a minor version may add
//!    optional fields, but a new node or edge kind needs a new major.
//! 5. `duplicate-node-id`: two nodes in the same graph share an `id`.
//! 6. `invalid-coordinate`: a node `position` is present (not `null`) and is
//!    not an object whose `x` and `y` are numbers that stay finite as `f32`.
//!    serde_json writes a non-finite `f32` as `null`, so `"x": null` is how a
//!    NaN position arrives.
//! 7. `dangling-edge`: an edge `from` or `to` names no node of its graph.
//! 8. Steps 4–7 for the nested graph of every `Subgraph` node, in node order;
//!    node ids are scoped to their own graph. Only the top-level
//!    `schema_version` is gated.
//!
//! Finally the Rust reader deserializes the typed [`Schematic`]; a failure
//! there is also `malformed`. TypeScript consumers render a subset of fields
//! and do not repeat this last step, so the corpus keeps every accepted
//! document fully typed.
//!
//! Known differences from the TypeScript mirrors (outside the corpus, not
//! produced by Ranvier): a required non-structural field that is missing
//! (for example a node `label`), a number beyond `f64` (`1e400`), a lone
//! surrogate escape in a string and nesting deeper than 128 levels are
//! `malformed` here but not rejected (or rejected as `invalid-coordinate`) there.

use super::{SCHEMA_VERSION, Schematic, is_supported_schema_version};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fmt;

/// Largest Schematic body, in bytes, that a consumer accepts: 1 MiB.
///
/// This is the same number as the accepted Studio Server relay body budget
/// (D-M428-3: 1 MiB), so a document that passes the relay also passes this
/// check. There is no node or edge count limit.
pub const MAX_SCHEMATIC_BYTES: usize = 1_048_576;

/// Why a Schematic document was rejected. Each variant maps 1:1 to a stable
/// class string ([`SchematicValidationError::class`]) shared with the
/// TypeScript consumers and the corpus manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SchematicValidationError {
    /// The body exceeds [`MAX_SCHEMATIC_BYTES`].
    #[non_exhaustive]
    TooLarge { len: usize, max: usize },
    /// Not JSON, or not shaped like a Schematic.
    #[non_exhaustive]
    Malformed { reason: String },
    /// `schema_version` is missing, malformed, or of an unsupported major.
    #[non_exhaustive]
    UnsupportedVersion { found: Option<String> },
    /// Two nodes of one graph share an id.
    #[non_exhaustive]
    DuplicateNodeId { id: String },
    /// A node position is not a pair of finite `f32` numbers.
    #[non_exhaustive]
    InvalidCoordinate { node_id: String },
    /// An edge endpoint names no node of its graph.
    #[non_exhaustive]
    DanglingEdge {
        from: String,
        to: String,
        missing: String,
    },
}

impl SchematicValidationError {
    /// Stable class string: `too-large`, `malformed`, `unsupported-version`,
    /// `duplicate-node-id`, `invalid-coordinate` or `dangling-edge`.
    pub fn class(&self) -> &'static str {
        match self {
            Self::TooLarge { .. } => "too-large",
            Self::Malformed { .. } => "malformed",
            Self::UnsupportedVersion { .. } => "unsupported-version",
            Self::DuplicateNodeId { .. } => "duplicate-node-id",
            Self::InvalidCoordinate { .. } => "invalid-coordinate",
            Self::DanglingEdge { .. } => "dangling-edge",
        }
    }
}

impl fmt::Display for SchematicValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { len, max } => {
                write!(f, "schematic is {len} bytes; the limit is {max} bytes")
            }
            Self::Malformed { reason } => write!(f, "schematic is malformed: {reason}"),
            Self::UnsupportedVersion { found } => write!(
                f,
                "unsupported schematic schema_version {}; supported major: {}",
                found.as_deref().unwrap_or("(missing)"),
                SCHEMA_VERSION.split('.').next().unwrap_or(SCHEMA_VERSION)
            ),
            Self::DuplicateNodeId { id } => write!(f, "duplicate schematic node id `{id}`"),
            Self::InvalidCoordinate { node_id } => {
                write!(f, "schematic node `{node_id}` has an invalid position")
            }
            Self::DanglingEdge { from, to, missing } => write!(
                f,
                "schematic edge `{from}` -> `{to}` refers to unknown node `{missing}`"
            ),
        }
    }
}

impl std::error::Error for SchematicValidationError {}

fn malformed(reason: impl Into<String>) -> SchematicValidationError {
    SchematicValidationError::Malformed {
        reason: reason.into(),
    }
}

/// Validates a Schematic JSON body and returns the typed document.
///
/// See the module documentation for the checks and their order.
pub fn validate_schematic_json(bytes: &[u8]) -> Result<Schematic, SchematicValidationError> {
    if bytes.len() > MAX_SCHEMATIC_BYTES {
        return Err(SchematicValidationError::TooLarge {
            len: bytes.len(),
            max: MAX_SCHEMATIC_BYTES,
        });
    }

    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| malformed(format!("invalid JSON: {error}")))?;
    let root = value
        .as_object()
        .ok_or_else(|| malformed("the document is not a JSON object"))?;

    check_version(root)?;
    check_graph(root, "the document")?;

    serde_json::from_value(value).map_err(|error| malformed(error.to_string()))
}

fn check_version(root: &Map<String, Value>) -> Result<(), SchematicValidationError> {
    match root.get("schema_version") {
        Some(Value::String(version)) if is_supported_schema_version(version) => Ok(()),
        Some(Value::String(version)) => Err(SchematicValidationError::UnsupportedVersion {
            found: Some(version.clone()),
        }),
        Some(other) => Err(SchematicValidationError::UnsupportedVersion {
            found: Some(other.to_string()),
        }),
        None => Err(SchematicValidationError::UnsupportedVersion { found: None }),
    }
}

struct GraphView<'a> {
    nodes: Vec<(&'a str, &'a Map<String, Value>)>,
    edges: Vec<(&'a str, &'a str)>,
}

/// Node kinds of this major. A new kind needs a new major (see module docs).
const NODE_UNIT_KINDS: [&str; 7] = [
    "Ingress",
    "Atom",
    "Synapse",
    "Egress",
    "FanOut",
    "FanIn",
    "StreamingTransition",
];
/// Edge kinds of this major.
const EDGE_UNIT_KINDS: [&str; 4] = ["Linear", "Jump", "Fault", "Parallel"];

/// A unit kind is a known string; a kind with data is a one-key object whose
/// key is `tagged` and whose payload passes `payload_ok`.
fn known_kind(
    kind: Option<&Value>,
    units: &[&str],
    tagged: &str,
    payload_ok: fn(&Value) -> bool,
) -> bool {
    match kind {
        Some(Value::String(name)) => units.contains(&name.as_str()),
        Some(Value::Object(map)) if map.len() == 1 => map.get(tagged).is_some_and(payload_ok),
        _ => false,
    }
}

fn graph_view<'a>(
    graph: &'a Map<String, Value>,
    context: &str,
) -> Result<GraphView<'a>, SchematicValidationError> {
    let nodes = graph
        .get("nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed(format!("{context} has no `nodes` array")))?;
    let edges = graph
        .get("edges")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed(format!("{context} has no `edges` array")))?;

    let nodes = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let node = node
                .as_object()
                .ok_or_else(|| malformed(format!("node {index} in {context} is not an object")))?;
            let id = node.get("id").and_then(Value::as_str).ok_or_else(|| {
                malformed(format!("node {index} in {context} has no string `id`"))
            })?;
            if !known_kind(
                node.get("kind"),
                &NODE_UNIT_KINDS,
                "Subgraph",
                Value::is_object,
            ) {
                return Err(malformed(format!(
                    "node `{id}` in {context} has no known `kind`"
                )));
            }
            Ok((id, node))
        })
        .collect::<Result<Vec<_>, _>>()?;

    let edges = edges
        .iter()
        .enumerate()
        .map(|(index, edge)| {
            let endpoint = |key: &str| {
                edge.get(key).and_then(Value::as_str).ok_or_else(|| {
                    malformed(format!("edge {index} in {context} has no string `{key}`"))
                })
            };
            let endpoints = (endpoint("from")?, endpoint("to")?);
            if !known_kind(
                edge.get("kind"),
                &EDGE_UNIT_KINDS,
                "Branch",
                Value::is_string,
            ) {
                return Err(malformed(format!(
                    "edge {index} in {context} has no known `kind`"
                )));
            }
            Ok(endpoints)
        })
        .collect::<Result<Vec<_>, _>>()?;

    Ok(GraphView { nodes, edges })
}

fn check_graph(graph: &Map<String, Value>, context: &str) -> Result<(), SchematicValidationError> {
    let view = graph_view(graph, context)?;

    let mut ids = HashSet::with_capacity(view.nodes.len());
    for (id, _) in &view.nodes {
        if !ids.insert(*id) {
            return Err(SchematicValidationError::DuplicateNodeId {
                id: (*id).to_string(),
            });
        }
    }

    for (id, node) in &view.nodes {
        if !valid_position(node.get("position")) {
            return Err(SchematicValidationError::InvalidCoordinate {
                node_id: (*id).to_string(),
            });
        }
    }

    for (from, to) in &view.edges {
        for endpoint in [from, to] {
            if !ids.contains(endpoint) {
                return Err(SchematicValidationError::DanglingEdge {
                    from: (*from).to_string(),
                    to: (*to).to_string(),
                    missing: (*endpoint).to_string(),
                });
            }
        }
    }

    for (id, node) in &view.nodes {
        if let Some(subgraph) = node
            .get("kind")
            .and_then(Value::as_object)
            .and_then(|kind| kind.get("Subgraph"))
        {
            let subgraph = subgraph.as_object().ok_or_else(|| {
                malformed(format!("the Subgraph of node `{id}` is not an object"))
            })?;
            check_graph(subgraph, &format!("the Subgraph of node `{id}`"))?;
        }
    }

    Ok(())
}

/// `None` and `null` mean "no position". Otherwise `x` and `y` must be numbers
/// that remain finite when narrowed to `f32` (the wire type of [`super::Position`]).
fn valid_position(position: Option<&Value>) -> bool {
    let position = match position {
        None | Some(Value::Null) => return true,
        Some(Value::Object(position)) => position,
        Some(_) => return false,
    };
    ["x", "y"].iter().all(|axis| {
        position
            .get(*axis)
            .and_then(Value::as_f64)
            .is_some_and(|value| (value as f32).is_finite())
    })
}
