use async_trait::async_trait;
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_runtime::{
    Axon, CompensationContext, CompensationHandle, CompensationHook, CompensationRetryPolicy,
    InMemoryPersistenceStore, PersistenceAutoComplete, PersistenceHandle, PersistenceStore,
    PersistenceTraceId,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Mutex;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct OrderFlowState {
    order_id: String,
    validated: bool,
    should_fail_payment: bool,
}

#[derive(Clone)]
struct ValidateOrder;

#[async_trait]
impl Transition<OrderFlowState, OrderFlowState> for ValidateOrder {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        mut state: OrderFlowState,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<OrderFlowState, Self::Error> {
        state.validated = true;
        Outcome::Next(state)
    }
}

#[derive(Clone)]
struct ChargePayment;

#[async_trait]
impl Transition<OrderFlowState, OrderFlowState> for ChargePayment {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        state: OrderFlowState,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<OrderFlowState, Self::Error> {
        if state.should_fail_payment {
            return Outcome::Fault("payment_declined".to_string());
        }
        Outcome::Next(state)
    }
}

#[derive(Clone)]
struct FinalizeOrder;

#[async_trait]
impl Transition<OrderFlowState, String> for FinalizeOrder {
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        state: OrderFlowState,
        _resources: &Self::Resources,
        _bus: &mut Bus,
    ) -> Outcome<String, Self::Error> {
        let tracking = format!("tracking-{}", state.order_id);
        Outcome::Next(tracking)
    }
}

fn build_order_axon() -> Axon<OrderFlowState, String, String> {
    Axon::<OrderFlowState, OrderFlowState, String>::new("OrderRecoveryFlow")
        .then(ValidateOrder)
        .then(ChargePayment)
        .then(FinalizeOrder)
}

fn print_trace_summary(label: &str, trace: &ranvier_runtime::PersistedTrace) {
    println!("\n== {} ==", label);
    println!("trace_id: {}", trace.trace_id);
    println!("circuit: {}", trace.circuit);
    println!("events: {}", trace.events.len());
    for event in &trace.events {
        println!(
            "  step={} outcome={} ts={}",
            event.step, event.outcome_kind, event.timestamp_ms
        );
    }
    println!("resumed_from_step: {:?}", trace.resumed_from_step);
    println!("completion: {:?}", trace.completion);
}

#[derive(Clone)]
struct RefundPaymentCompensation {
    failures_remaining: Arc<Mutex<u32>>,
}

impl RefundPaymentCompensation {
    fn new(failures_before_success: u32) -> Self {
        Self {
            failures_remaining: Arc::new(Mutex::new(failures_before_success)),
        }
    }
}

#[async_trait]
impl CompensationHook for RefundPaymentCompensation {
    async fn compensate(&self, context: CompensationContext) -> anyhow::Result<()> {
        let mut failures_remaining = self.failures_remaining.lock().await;
        if *failures_remaining > 0 {
            *failures_remaining -= 1;
            println!(
                "[compensate] trace={} transient failure, retry pending",
                context.trace_id
            );
            return Err(anyhow::anyhow!("transient compensation failure"));
        }

        println!(
            "[compensate] trace={} circuit={} reason={} step={}",
            context.trace_id, context.circuit, context.fault_kind, context.fault_step
        );
        // In a real service this would call an idempotent refund/reversal API.
        Ok(())
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let store_impl = Arc::new(InMemoryPersistenceStore::new());
    let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
    let handle = PersistenceHandle::from_arc(store_dyn);
    let trace_id = "order-1001";

    // First run (simulated process before crash): payment fault, keep trace open.
    let mut bus1 = ranvier_core::ranvier_bus!(
        handle.clone(),
        PersistenceTraceId::new(trace_id),
        PersistenceAutoComplete(false),
    );

    let axon = build_order_axon();
    let first_input = OrderFlowState {
        order_id: "1001".to_string(),
        validated: false,
        should_fail_payment: true,
    };
    let first_outcome = axon.execute(first_input, &(), &mut bus1).await;
    println!("first run outcome: {:?}", first_outcome);

    let first_trace = store_impl
        .load(trace_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing trace after first run"))?;
    print_trace_summary("after first run", &first_trace);

    // A business Fault is terminal. Running the same trace again with a
    // corrected input does not rewrite it: the runtime compares the input with
    // the recorded one and stops before any effect (ResumeInput). Resumption is
    // for interrupted executions (crash, store outage), which continue with the
    // same trace ID and the same input; see the persistence ops runbook,
    // Scenario A. Never call `store.resume()` or pick a cursor by hand.
    let mut bus2 = ranvier_core::ranvier_bus!(
        handle.clone(),
        PersistenceTraceId::new(trace_id),
        PersistenceAutoComplete(true),
    );
    let corrected_input = OrderFlowState {
        order_id: "1001".to_string(),
        validated: false,
        should_fail_payment: false,
    };
    let refused = axon.execute(corrected_input.clone(), &(), &mut bus2).await;
    println!("same trace, corrected input: {:?}", refused);
    let unchanged = store_impl
        .load(trace_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing trace after the refused run"))?;
    println!(
        "trace {} unchanged: {}",
        trace_id,
        unchanged.events.len() == first_trace.events.len()
    );

    // Forward recovery for a business fault: a new execution (new trace ID)
    // with the corrected input.
    let retry_trace_id = "order-1001-retry-1";
    let mut bus_retry = ranvier_core::ranvier_bus!(
        handle.clone(),
        PersistenceTraceId::new(retry_trace_id),
        PersistenceAutoComplete(true),
    );
    let second_outcome = axon.execute(corrected_input, &(), &mut bus_retry).await;
    println!("new trace, corrected input: {:?}", second_outcome);

    let final_trace = store_impl
        .load(retry_trace_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing trace after the new execution"))?;
    print_trace_summary("after the new execution", &final_trace);

    // Third run (compensation demo): fault with irreversible side-effect compensation hook.
    let compensation_trace_id = "order-2001";
    let mut bus3 = ranvier_core::ranvier_bus!(
        handle,
        PersistenceTraceId::new(compensation_trace_id),
        CompensationHandle::from_hook(RefundPaymentCompensation::new(1)),
        CompensationRetryPolicy {
            max_attempts: 2,
            backoff_ms: 0,
        },
    );

    let compensation_input = OrderFlowState {
        order_id: "2001".to_string(),
        validated: false,
        should_fail_payment: true,
    };
    let compensation_outcome = axon.execute(compensation_input, &(), &mut bus3).await;
    println!(
        "third run (compensation) outcome: {:?}",
        compensation_outcome
    );

    let compensation_trace = store_impl
        .load(compensation_trace_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("missing trace after compensation run"))?;
    print_trace_summary("after compensation run", &compensation_trace);

    Ok(())
}
