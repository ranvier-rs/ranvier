//! # Inspector Demo
//!
//! Demonstrates the Ranvier Inspector: an operations endpoint next to an Axon
//! circuit, with its structure, per-node metrics and stalled nodes.
//!
//! ## Run
//! ```bash
//! cargo run -p inspector-demo
//! ```
//!
//! ## Key APIs
//! - `Inspector::new(schematic, port)` — create an Inspector server
//! - `ranvier_inspector::layer()` — `tracing` layer that measures each node
//! - `metrics::snapshot_circuit(name)` — sliding-window p50/p95/p99 latency
//!
//! ## Endpoints used here (development mode)
//! ```bash
//! # Circuit structure
//! curl http://localhost:9100/schematic | jq
//!
//! # Prometheus metrics: throughput, errors and latency per node
//! curl http://localhost:9100/metrics
//!
//! # Nodes that run longer than the stall threshold
//! curl http://localhost:9100/api/v1/stalls | jq
//! ```
//!
//! With a persistence store the Inspector also lists open workflows, diagnoses
//! a stopped one and applies operator actions; see the persistence runbook.

use async_trait::async_trait;
use ranvier_core::bus::Bus;
use ranvier_core::outcome::Outcome;
use ranvier_core::transition::Transition;
use ranvier_inspector::Inspector;
use ranvier_inspector::metrics;
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};
use tracing_subscriber::prelude::*;

type DemoError = Box<dyn std::error::Error + Send + Sync>;
fn local_demo_outcome<T, E>(
    report: ranvier_runtime::ExecutionReport<Outcome<T, E>>,
) -> Result<Outcome<T, E>, DemoError> {
    if report
        .cleanup()
        .is_some_and(|cleanup| !cleanup.is_complete())
    {
        return Err("Execution requires reconciliation before retry".into());
    }
    match report {
        ranvier_runtime::ExecutionReport::Unpersisted { result, .. } => Ok(result),
        _ => Err("Execution requires reconciliation before retry".into()),
    }
}

// ── Domain types ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OrderRequest {
    order_id: String,
    customer: String,
    amount: f64,
    items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ValidatedOrder {
    order_id: String,
    customer: String,
    amount: f64,
    items: Vec<String>,
    validated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProcessedOrder {
    order_id: String,
    status: String,
    total: f64,
}

// ── Transitions ───────────────────────────────────────────────────────────

#[derive(Clone)]
struct ValidateOrder;

#[async_trait]
impl Transition<OrderRequest, ValidatedOrder> for ValidateOrder {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: OrderRequest,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<ValidatedOrder, String> {
        if input.items.is_empty() {
            return Outcome::Fault("Order has no items".to_string());
        }
        if !input.amount.is_finite() || input.amount <= 0.0 {
            return Outcome::Fault("Invalid amount".to_string());
        }

        Outcome::Next(ValidatedOrder {
            order_id: input.order_id,
            customer: input.customer,
            amount: input.amount,
            items: input.items,
            validated: true,
        })
    }
}

#[derive(Clone)]
struct ProcessOrder;

#[async_trait]
impl Transition<ValidatedOrder, ProcessedOrder> for ProcessOrder {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: ValidatedOrder,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<ProcessedOrder, String> {
        if !input.validated
            || !input.amount.is_finite()
            || input.amount <= 0.0
            || input.items.is_empty()
        {
            return Outcome::Fault("Invalid validated order".into());
        }
        // Simulate processing delay
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        Outcome::Next(ProcessedOrder {
            order_id: input.order_id,
            status: "completed".to_string(),
            total: input.amount,
        })
    }
}

// ── Main ──────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // The layer measures every node of every Axon that runs in this process.
    tracing_subscriber::registry()
        .with(ranvier_inspector::layer())
        .init();

    // Build the Axon circuit
    let axon = Axon::<OrderRequest, OrderRequest, String>::new("OrderPipeline")
        .then(ValidateOrder)
        .then(ProcessOrder);

    // Clone the schematic for Inspector before running
    let schematic = axon.schematic().clone();

    // Start Inspector server on port 9100 (development mode)
    let inspector = Inspector::new(schematic, 9100)
        .with_mode("dev")
        .with_auth_enforcement(false)
        .allow_unauthenticated();

    println!("Inspector demo starting...");
    println!("  Schematic:  http://localhost:9100/schematic");
    println!("  Metrics:    http://localhost:9100/metrics");
    println!("  Stalls:     http://localhost:9100/api/v1/stalls");
    println!();

    // Spawn the Inspector server in the background
    let mut server = tokio::spawn(async move { inspector.serve().await });

    // Give the server a moment to start
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // Run sample orders to generate metrics
    let sample_orders = vec![
        OrderRequest {
            order_id: "ORD-001".into(),
            customer: "Alice".into(),
            amount: 99.99,
            items: vec!["Widget A".into(), "Widget B".into()],
        },
        OrderRequest {
            order_id: "ORD-002".into(),
            customer: "Bob".into(),
            amount: 249.50,
            items: vec!["Gadget X".into()],
        },
        OrderRequest {
            order_id: "ORD-003".into(),
            customer: "Charlie".into(),
            amount: 1500.00,
            items: vec![
                "Premium Kit".into(),
                "Add-on Pack".into(),
                "Support Plan".into(),
            ],
        },
    ];

    for order in &sample_orders {
        let mut bus = Bus::new();
        let result = local_demo_outcome(axon.execute(order.clone(), &(), &mut bus).await)?;
        if !matches!(result, Outcome::Next(ref processed) if processed.order_id == order.order_id && processed.total == order.amount && processed.status == "completed")
        {
            server.abort();
            return Err("Inspector sample did not match expected result".into());
        }
    }

    // Show metrics snapshot
    println!();
    if let Some(snapshot) = metrics::snapshot_circuit("OrderPipeline") {
        println!("Metrics snapshot for '{}':", snapshot.circuit);
        for (node_id, node) in &snapshot.nodes {
            println!(
                "  {node_id}: throughput={}, errors={}, p50={:.1}ms, p95={:.1}ms, p99={:.1}ms",
                node.throughput,
                node.error_count,
                node.latency_p50,
                node.latency_p95,
                node.latency_p99
            );
        }
    }

    println!();
    println!("Inspector is running. Press Ctrl+C to stop.");
    println!("Try: curl http://localhost:9100/schematic | jq");

    // Keep running for interactive exploration
    tokio::select! {
        result = &mut server => {
            match result {
                Ok(Ok(())) => return Err("Inspector server stopped unexpectedly".into()),
                _ => return Err("Inspector server failed".into()),
            }
        }
        signal = tokio::signal::ctrl_c() => { signal?; }
    }
    server.abort();
    let _ = server.await;
    println!("Shutting down.");

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn actual_chain_accepts_sample_and_rejects_nonfinite_amounts() {
        let flow = Axon::<OrderRequest, OrderRequest, String>::new("test-inspector")
            .then(ValidateOrder)
            .then(ProcessOrder);
        let request = OrderRequest {
            order_id: "id".into(),
            customer: "demo".into(),
            amount: 99.99,
            items: vec!["item".into()],
        };
        let result =
            local_demo_outcome(flow.execute(request.clone(), &(), &mut Bus::new()).await).unwrap();
        assert!(
            matches!(result, Outcome::Next(value) if value.order_id == "id" && value.total == 99.99)
        );
        for amount in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            let mut invalid = request.clone();
            invalid.amount = amount;
            assert!(matches!(
                local_demo_outcome(flow.execute(invalid, &(), &mut Bus::new()).await).unwrap(),
                Outcome::Fault(_)
            ));
        }
        let forged = ValidatedOrder {
            order_id: "id".into(),
            customer: "demo".into(),
            amount: 1.0,
            items: vec!["item".into()],
            validated: false,
        };
        assert!(matches!(
            ProcessOrder.run(forged, &(), &mut Bus::new()).await,
            Outcome::Fault(_)
        ));
    }
}
