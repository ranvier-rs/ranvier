//! Operator actions (O3): the reconciliation procedures of the persistence
//! runbook as plans that one atomic store call writes
//! ([`PersistenceStore::apply_operator_batch`]).
//!
//! [`plan_operator_action`] checks that the action fits the trace's
//! reconciliation state, builds the events, intervention and completion the
//! runbook procedure writes, and reports the state the trace would have.
//! Nothing is written by planning; a dry run returns the plan as is.
//!
//! | Action | Runbook | Applies to | Human approval |
//! |---|---|---|---|
//! | `record_ran` | procedure 1 | pending intent on a business step | yes |
//! | `rerun_step` | procedure 2 | pending intent on a business step | no if the step is declared rerun-safe |
//! | `give_up` | procedure 3 | pending intent on a business step, or open | yes |
//! | `complete` | procedure 4 | terminal event without completion | no |
//! | `record_compensation` | procedure 5 | pending external compensation | yes |
//!
//! [`PersistenceStore::apply_operator_batch`]: crate::persistence::PersistenceStore::apply_operator_batch

use crate::persistence::{
    CompletionState, Intervention, OperatorBatch, PersistedTrace, PersistenceEnvelope,
    PersistenceEventType, TraceReconciliation, apply_operator_batch_to,
};
use ranvier_core::schematic::Schematic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Node id the runtime uses for external compensation intents.
pub const EXTERNAL_COMPENSATION_NODE: &str = "external-compensation";

/// An operator action on one stored trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum OperatorAction {
    /// Procedure 1: the pending effect ran. `result` is the step's outcome in
    /// the form `Outcome` serializes to (`{"Next": value}`, `{"Branch": [..]}`,
    /// `{"Jump": [..]}` or `{"Emit": [..]}`). Its value type is not checked
    /// here; a value of the wrong shape stops the next run with
    /// `RecoveryPayload`.
    RecordRan { result: Value },
    /// Procedure 2: the pending effect did not run and must run again with
    /// `input`, or without one with the input recorded when the step started.
    /// The intent is closed with `fault` (default
    /// `{"Fault": "operator: rerun_step"}`; give your error type's form when
    /// it is not a string) and a jump to the step is bound to the new
    /// revision.
    RerunStep {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<Value>,
        #[serde(default)]
        fault: Option<Value>,
    },
    /// Procedure 3: give the execution up. `fault` (`{"Fault": error}`) closes
    /// the pending intent, if any, and is the terminal payload; the trace is
    /// completed as `Fault`.
    GiveUp { fault: Value },
    /// Procedure 4: record the completion that matches the terminal event.
    Complete,
    /// Procedure 5: the compensation ran (confirmed in the external system).
    /// Records it, writes the terminal event with the original fault and
    /// completes the trace as `Compensated`.
    RecordCompensation,
}

impl OperatorAction {
    /// Wire name (`record_ran`, `rerun_step`, ...).
    pub fn name(&self) -> &'static str {
        match self {
            Self::RecordRan { .. } => "record_ran",
            Self::RerunStep { .. } => "rerun_step",
            Self::GiveUp { .. } => "give_up",
            Self::Complete => "complete",
            Self::RecordCompensation => "record_compensation",
        }
    }
}

/// Why an action cannot be planned. `code` is stable on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperatorActionError {
    pub code: &'static str,
    pub message: String,
}

impl OperatorActionError {
    fn not_applicable(message: impl Into<String>) -> Self {
        Self {
            code: "action_not_applicable",
            message: message.into(),
        }
    }
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "invalid_action_input",
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OperatorActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for OperatorActionError {}

/// What an action writes and the state it leaves.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct OperatorActionPlan {
    pub trace_id: String,
    pub action: &'static str,
    /// Step the action is about, when there is one.
    pub step: Option<u64>,
    /// Label of that step in the current Schematic, when known.
    pub label: Option<String>,
    /// The batch one store call writes.
    pub batch: OperatorBatch,
    /// The reconciliation state after the batch.
    pub resulting_state: String,
    /// Whether the action needs a second person's approval (see the module
    /// table).
    pub needs_approval: bool,
}

/// Plan `action` on `trace`. `rerun_safe` holds the step labels the
/// application declared safe to run again; `operator` is recorded on the
/// intervention of `rerun_step`.
pub fn plan_operator_action(
    trace: &PersistedTrace,
    schematic: &Schematic,
    action: &OperatorAction,
    operator: Option<&str>,
    rerun_safe: &HashSet<String>,
    now_ms: u64,
) -> Result<OperatorActionPlan, OperatorActionError> {
    let revision = trace.events.len() as u64;
    let Some(first) = trace.events.first() else {
        return Err(OperatorActionError::not_applicable(
            "the trace has no events",
        ));
    };
    let event = |sequence: u64,
                 event_type: PersistenceEventType,
                 step: u64,
                 node_id: Option<String>,
                 outcome_kind: &str,
                 payload: Option<Value>| PersistenceEnvelope {
        trace_id: trace.trace_id.clone(),
        circuit: first.circuit.clone(),
        schematic_version: first.schematic_version.clone(),
        event_sequence: sequence,
        event_type,
        step,
        node_id,
        outcome_kind: outcome_kind.to_owned(),
        timestamp_ms: now_ms,
        payload_hash: None,
        payload,
    };
    let label_of = |step: u64| schematic.nodes.get(step as usize).map(|n| n.label.clone());
    let reconciliation = trace.reconciliation();
    let pending_business = || match &reconciliation {
        TraceReconciliation::PendingIntent { step, node_id, .. }
            if node_id.as_deref() != Some(EXTERNAL_COMPENSATION_NODE) =>
        {
            Ok((*step, node_id.clone()))
        }
        other => Err(OperatorActionError::not_applicable(format!(
            "{} needs an open intent on a business step; the trace is {}",
            action.name(),
            state_name(other)
        ))),
    };

    let mut batch = OperatorBatch::new(revision);
    let mut needs_approval = true;
    let mut subject_step = None;
    match action {
        OperatorAction::RecordRan { result } => {
            let (step, node_id) = pending_business()?;
            let kind = outcome_kind(result, &["Next", "Branch", "Jump", "Emit"])?;
            subject_step = Some(step);
            batch = batch.with_event(event(
                revision,
                PersistenceEventType::Result,
                step,
                node_id,
                kind,
                Some(result.clone()),
            ));
        }
        OperatorAction::RerunStep { input, fault } => {
            let (step, node_id) = pending_business()?;
            let label = label_of(step).ok_or_else(|| {
                OperatorActionError::not_applicable(format!(
                    "step {step} is not in the current Schematic; a jump cannot address it"
                ))
            })?;
            let fault = fault
                .clone()
                .unwrap_or_else(|| serde_json::json!({ "Fault": "operator: rerun_step" }));
            outcome_kind(&fault, &["Fault"])?;
            // An intent holds the step's input. A unit input is stored as no
            // payload, which reads as `null`.
            let is_intent = |e: &&PersistenceEnvelope| e.event_type == PersistenceEventType::Intent;
            let intent = trace.events.iter().rfind(is_intent);
            let input = input
                .clone()
                .or_else(|| intent?.payload.clone())
                .unwrap_or(Value::Null);
            subject_step = Some(step);
            needs_approval = !rerun_safe.contains(&label);
            batch = batch
                .with_event(event(
                    revision,
                    PersistenceEventType::Result,
                    step,
                    node_id,
                    "Fault",
                    Some(fault),
                ))
                .with_intervention(Intervention {
                    target_node: label,
                    payload_override: Some(input),
                    timestamp_ms: now_ms,
                    expected_event_sequence: revision + 1,
                    operator: operator.map(str::to_owned),
                });
        }
        OperatorAction::GiveUp { fault } => {
            outcome_kind(fault, &["Fault"])?;
            let mut sequence = revision;
            let terminal_step = match &reconciliation {
                TraceReconciliation::PendingIntent { step, node_id, .. }
                    if node_id.as_deref() != Some(EXTERNAL_COMPENSATION_NODE) =>
                {
                    batch = batch.with_event(event(
                        sequence,
                        PersistenceEventType::Result,
                        *step,
                        node_id.clone(),
                        "Fault",
                        Some(fault.clone()),
                    ));
                    sequence += 1;
                    subject_step = Some(*step);
                    step + 1
                }
                TraceReconciliation::Open => {
                    trace.events.iter().map(|e| e.step).max().unwrap_or(0) + 1
                }
                other => {
                    return Err(OperatorActionError::not_applicable(format!(
                        "give_up needs an open trace or an open intent on a business step; the trace is {}",
                        state_name(other)
                    )));
                }
            };
            batch = batch
                .with_event(event(
                    sequence,
                    PersistenceEventType::Terminal,
                    terminal_step,
                    None,
                    "Fault",
                    Some(fault.clone()),
                ))
                .with_completion(CompletionState::Fault);
        }
        OperatorAction::Complete => {
            if reconciliation != TraceReconciliation::TerminalWithoutCompletion {
                return Err(OperatorActionError::not_applicable(format!(
                    "complete needs a terminal event without completion; the trace is {}",
                    state_name(&reconciliation)
                )));
            }
            needs_approval = false;
            batch = batch.with_completion(completion_for_terminal(trace)?);
        }
        OperatorAction::RecordCompensation => {
            let step = match &reconciliation {
                TraceReconciliation::PendingIntent { step, node_id, .. }
                    if node_id.as_deref() == Some(EXTERNAL_COMPENSATION_NODE) =>
                {
                    *step
                }
                other => {
                    return Err(OperatorActionError::not_applicable(format!(
                        "record_compensation needs an open external compensation; the trace is {}",
                        state_name(other)
                    )));
                }
            };
            let failed = trace
                .events
                .iter()
                .rev()
                .find(|e| e.event_type == PersistenceEventType::Result);
            let terminal_kind = match failed.map(|e| e.outcome_kind.as_str()) {
                Some("Cancelled") => "Cancelled",
                _ => "Fault",
            };
            subject_step = Some(step);
            batch = batch
                .with_event(event(
                    revision,
                    PersistenceEventType::Compensation,
                    step,
                    Some(EXTERNAL_COMPENSATION_NODE.to_owned()),
                    "Compensated",
                    Some(serde_json::json!({ "outcome": "completed" })),
                ))
                .with_event(event(
                    revision + 1,
                    PersistenceEventType::Terminal,
                    step + 1,
                    None,
                    terminal_kind,
                    failed.and_then(|e| e.payload.clone()),
                ))
                .with_completion(CompletionState::Compensated);
        }
    }

    // Check the batch the way the store will, on a copy.
    let mut after = trace.clone();
    apply_operator_batch_to(&mut after, &batch)
        .map_err(|error| OperatorActionError::not_applicable(format!("{error:#}")))?;
    Ok(OperatorActionPlan {
        trace_id: trace.trace_id.clone(),
        action: action.name(),
        step: subject_step,
        label: subject_step.and_then(label_of),
        resulting_state: state_name(&after.reconciliation()).to_owned(),
        batch,
        needs_approval,
    })
}

fn outcome_kind<'a>(value: &Value, allowed: &[&'a str]) -> Result<&'a str, OperatorActionError> {
    let object = value.as_object().filter(|object| object.len() == 1);
    let key = object.and_then(|object| object.keys().next());
    match key.and_then(|key| allowed.iter().find(|allowed| **allowed == key.as_str())) {
        Some(kind) => Ok(kind),
        None => Err(OperatorActionError::invalid(format!(
            "expected an outcome object with one key of {}",
            allowed.join(", ")
        ))),
    }
}

/// Procedure 4's rule: terminal `Fault` and `Cancelled` keep their state, or
/// are `Compensated` when compensation completed before the terminal event;
/// any other terminal outcome is `Success`.
fn completion_for_terminal(trace: &PersistedTrace) -> Result<CompletionState, OperatorActionError> {
    let terminal = trace
        .events
        .iter()
        .rev()
        .find(|e| e.event_type == PersistenceEventType::Terminal)
        .ok_or_else(|| OperatorActionError::not_applicable("no terminal event"))?;
    let compensated = trace.events.iter().any(|e| {
        e.event_type == PersistenceEventType::Compensation && e.outcome_kind == "Compensated"
    });
    match terminal.outcome_kind.as_str() {
        "Fault" | "Cancelled" if compensated => Ok(CompletionState::Compensated),
        "Fault" => Ok(CompletionState::Fault),
        "Cancelled" => Ok(CompletionState::Cancelled),
        // As the runtime completes a run: anything but a fault is success.
        _ => Ok(CompletionState::Success),
    }
}

/// Wire name of a reconciliation state.
pub fn state_name(state: &TraceReconciliation) -> &'static str {
    match state {
        TraceReconciliation::Open => "open",
        TraceReconciliation::PendingIntent { .. } => "pending_intent",
        TraceReconciliation::TerminalWithoutCompletion => "terminal_without_completion",
        TraceReconciliation::Completed(CompletionState::Success) => "completed_success",
        TraceReconciliation::Completed(CompletionState::Fault) => "completed_fault",
        TraceReconciliation::Completed(CompletionState::Cancelled) => "completed_cancelled",
        TraceReconciliation::Completed(CompletionState::Compensated) => "completed_compensated",
        TraceReconciliation::CompletedWithoutTerminal => "completed_without_terminal",
        TraceReconciliation::Invalid { .. } => "invalid",
    }
}
