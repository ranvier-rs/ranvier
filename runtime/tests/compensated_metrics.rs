//! A compensated step in the Inspector's node metrics.
//!
//! The test has its own binary: `tracing` caches per process whether a span is
//! wanted, so a test without a subscriber running at the same time could turn
//! the span off for this one.
#![cfg(feature = "inspector")]

use ranvier_core::timeline::{Timeline, TimelineEvent};
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_runtime::Axon;
use ranvier_runtime::persistence::CompensationAutoTrigger;
use tracing_subscriber::prelude::*;

/// A step that faults and is compensated is still an error of that step: its
/// span records the outcome, and the time it took is measured.
#[tokio::test]
async fn a_compensated_fault_counts_as_an_error_of_its_node() {
    #[derive(Clone)]
    struct FailSlowly;
    #[async_trait::async_trait]
    impl Transition<u32, u32> for FailSlowly {
        type Error = String;
        type Resources = ();
        async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<u32, String> {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            Outcome::Fault("declined".to_owned())
        }
    }
    #[derive(Clone)]
    struct Refund;
    #[async_trait::async_trait]
    impl Transition<u32, ()> for Refund {
        type Error = String;
        type Resources = ();
        async fn run(&self, _: u32, _: &(), _: &mut Bus) -> Outcome<(), String> {
            Outcome::Next(())
        }
    }

    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::registry().with(ranvier_inspector::layer()),
    );
    let axon =
        Axon::<u32, u32, String>::new("compensated-fault").then_compensated(FailSlowly, Refund);
    let mut bus = Bus::new();
    bus.insert(CompensationAutoTrigger(true));
    bus.insert(Timeline::new());
    let _ = axon.execute(1, &(), &mut bus).await;

    let snapshot = ranvier_inspector::metrics::snapshot_circuit("compensated-fault")
        .expect("metrics of the circuit");
    let (_, node) = snapshot
        .nodes
        .iter()
        .find(|(name, _)| name.contains("FailSlowly"))
        .expect("metrics of the failed step");
    assert_eq!((node.sample_count, node.error_count), (1, 1));

    let timeline = bus.read::<Timeline>().expect("timeline");
    let slowest = timeline
        .events
        .iter()
        .filter_map(|event| match event {
            TimelineEvent::NodeExit { duration_ms, .. } => Some(*duration_ms),
            _ => None,
        })
        .max();
    assert!(slowest >= Some(25), "measured duration: {slowest:?}");
}
