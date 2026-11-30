//! A schematic produced by the Axon builder passes the boundary validator
//! (`ranvier_core::schematic::validate_schematic_json`, M428), so the
//! structural checks never reject what Ranvier itself writes.

use async_trait::async_trait;
use ranvier_core::prelude::*;
use ranvier_core::schematic::validate_schematic_json;
use ranvier_runtime::{Axon, ParallelStrategy};
use std::sync::Arc;

#[derive(Clone)]
struct Step(&'static str);

#[async_trait]
impl Transition<i32, i32> for Step {
    type Error = String;
    type Resources = ();
    fn label(&self) -> String {
        self.0.to_string()
    }
    async fn run(&self, state: i32, _res: &(), _bus: &mut Bus) -> Outcome<i32, String> {
        Outcome::Next(state + 1)
    }
}

#[derive(Clone)]
struct Undo;

#[async_trait]
impl Transition<i32, ()> for Undo {
    type Error = String;
    type Resources = ();
    async fn run(&self, _state: i32, _res: &(), _bus: &mut Bus) -> Outcome<(), String> {
        Outcome::Next(())
    }
}

#[test]
fn builder_schematic_passes_boundary_validation() {
    let branches: Vec<Arc<dyn Transition<i32, i32, Resources = (), Error = String> + Send + Sync>> =
        vec![Arc::new(Step("left")), Arc::new(Step("right"))];
    let axon = Axon::<i32, i32, String, ()>::new("ValidatedFlow")
        .then(Step("first"))
        .then_compensated(Step("charge"), Undo)
        .then(Step("reserve"))
        .compensate_with(Undo)
        .branch("rejected", "Rejected")
        .parallel(branches, ParallelStrategy::AllMustSucceed)
        .then(Step("last"));

    let json = serde_json::to_vec(&axon.schematic).expect("serialize schematic");
    let validated = validate_schematic_json(&json)
        .unwrap_or_else(|error| panic!("builder output rejected as {}: {error}", error.class()));
    assert_eq!(validated.nodes.len(), axon.schematic.nodes.len());
    assert_eq!(validated.edges.len(), axon.schematic.edges.len());
}
