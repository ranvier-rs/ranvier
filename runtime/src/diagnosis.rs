//! Read-only diagnosis of a stored trace (`ranvier.diagnosis.v1`).
//!
//! [`diagnose`] explains where a workflow stopped and what an operator (or an
//! operations agent) can safely do next, from the stored history alone. It
//! never changes the trace. It says what the record can show honestly: an
//! effect whose intent has no result is `unknown`, because the store cannot
//! tell whether the external system applied it.
//!
//! Step labels come from the current Axon's Schematic by step number. Node ids
//! are generated per build, so they cannot match across processes. When the
//! trace was written by another schematic version, labels are `None` and
//! `schematic_match` is `false`.

use crate::persistence::{
    CompletionState, PersistedTrace, PersistenceEventType, TraceReconciliation,
};
use ranvier_core::schematic::Schematic;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Value of [`Diagnosis::kind`].
pub const DIAGNOSIS_KIND: &str = "ranvier.diagnosis.v1";

/// State of one step in the stored history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepState {
    /// A result other than `Fault` is recorded.
    Completed,
    /// A `Fault` result is recorded.
    Failed,
    /// An intent is recorded without a result.
    Interrupted,
    /// Nothing is recorded for the step.
    NotStarted,
}

/// What the record shows about a step's external effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EffectState {
    /// The step's result is recorded as `Next` (or another non-fault outcome).
    Applied,
    /// The step never started.
    NotApplied,
    /// Started without a recorded result, or ended in a `Fault` whose meaning
    /// (permanent failure or unknown result) only the application knows.
    Unknown,
}

/// Why the workflow stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StopCause {
    /// An effect intent is open: the process stopped, the acknowledgement was
    /// lost or the run was cancelled mid-effect. The store cannot tell which.
    Interrupted,
    /// A `Fault` result is recorded; see [`Diagnosis::fault`].
    Fault,
    /// The trace completed as cancelled.
    Cancelled,
    /// Nothing stopped it: it completed successfully or never started an effect.
    None,
}

/// A read-only recommendation. 0.53 never executes these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NextActionKind {
    /// Check in the external system whether the step's effect happened.
    ConfirmExternal,
    /// No open intent and no terminal: run the same trace again with its input.
    RerunTrace,
    /// The terminal is recorded but completion is not: record completion.
    Complete,
    /// The run ended in a fault: decide between failing and compensating.
    ReviewFault,
    /// The history cannot be reconstructed; investigate before any write.
    Investigate,
}

/// One step of [`Diagnosis::steps`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DiagnosisStep {
    pub step: u64,
    /// Label in the current Schematic; `None` when the versions differ.
    pub label: Option<String>,
    pub state: StepState,
    pub effect: EffectState,
    /// A compensation event is recorded for this step.
    pub compensated: bool,
}

/// One item of [`Diagnosis::next`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NextAction {
    pub action: NextActionKind,
    pub step: Option<u64>,
    pub reason: String,
    /// For `confirm_external`: the application declared this step safe to run
    /// again with the same input ([`DiagnosisOptions::rerun_safe`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerun_safe: Option<bool>,
}

/// `ranvier.diagnosis.v1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Diagnosis {
    pub kind: String,
    pub trace_id: String,
    pub circuit: String,
    pub schematic_version: String,
    /// The trace was written by the schematic version being used to label it.
    pub schematic_match: bool,
    /// Number of stored events.
    pub revision: u64,
    pub last_event_ms: Option<u64>,
    /// `open`, `pending_intent`, `terminal_without_completion`, `completed`,
    /// `completed_without_terminal` or `invalid`.
    pub reconciliation: String,
    /// `success`, `fault` or `cancelled` when completed.
    pub completion: Option<String>,
    pub steps: Vec<DiagnosisStep>,
    pub cause: StopCause,
    /// The recorded fault payload, only with [`DiagnosisOptions::include_fault`].
    pub fault: Option<serde_json::Value>,
    pub next: Vec<NextAction>,
}

/// How [`diagnose`] reports application data and policy.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct DiagnosisOptions {
    /// Include the recorded fault payload. It is application data: callers
    /// that expose diagnoses must apply their own redaction first.
    pub include_fault: bool,
    /// Step labels the application declares safe to run again with the same
    /// input (for example because the provider call carries an idempotency
    /// key). Changes only the recommendation, never runtime behaviour.
    pub rerun_safe: HashSet<String>,
}

impl DiagnosisOptions {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_fault_payload(mut self) -> Self {
        self.include_fault = true;
        self
    }
    pub fn with_rerun_safe(mut self, label: impl Into<String>) -> Self {
        self.rerun_safe.insert(label.into());
        self
    }
}

#[derive(Default)]
struct StepRecord {
    intent: bool,
    result: Option<String>,
    compensated: bool,
}

fn completion_name(completion: &CompletionState) -> &'static str {
    match completion {
        CompletionState::Success => "success",
        CompletionState::Fault => "fault",
        CompletionState::Cancelled => "cancelled",
        CompletionState::Compensated => "compensated",
    }
}

/// Diagnoses `trace` against the schematic of the Axon that runs it.
pub fn diagnose(
    trace: &PersistedTrace,
    schematic: &Schematic,
    options: &DiagnosisOptions,
) -> Diagnosis {
    let schematic_match = trace.schematic_version == schematic.effective_version();
    let mut records: BTreeMap<u64, StepRecord> = BTreeMap::new();
    let mut fault_payload = None;
    for event in &trace.events {
        match event.event_type {
            PersistenceEventType::Intent if event.node_id.is_some() => {
                // A later run's intent reopens the step until its result.
                let record = records.entry(event.step).or_default();
                record.intent = true;
                record.result = None;
            }
            PersistenceEventType::Result if event.node_id.is_some() => {
                let record = records.entry(event.step).or_default();
                record.result = Some(event.outcome_kind.clone());
                if event.outcome_kind == "Fault" {
                    fault_payload = event
                        .payload
                        .as_ref()
                        .map(|payload| payload.get("Fault").cloned().unwrap_or(payload.clone()));
                }
            }
            PersistenceEventType::Compensation => {
                records.entry(event.step).or_default().compensated = true;
            }
            _ => {}
        }
    }
    // Steps are node positions after the ingress node (step 0).
    let last_step = if schematic_match {
        schematic.nodes.len().saturating_sub(1) as u64
    } else {
        records.keys().next_back().copied().unwrap_or(0)
    };
    let label_of = |step: u64| {
        schematic_match
            .then(|| {
                schematic
                    .nodes
                    .get(step as usize)
                    .map(|node| node.label.clone())
            })
            .flatten()
    };
    let steps: Vec<DiagnosisStep> = (1..=last_step)
        .map(|step| {
            let record = records.get(&step);
            let (state, effect) = match record {
                Some(StepRecord {
                    result: Some(kind), ..
                }) if kind == "Fault" => (StepState::Failed, EffectState::Unknown),
                Some(StepRecord {
                    result: Some(_), ..
                }) => (StepState::Completed, EffectState::Applied),
                Some(StepRecord { intent: true, .. }) => {
                    (StepState::Interrupted, EffectState::Unknown)
                }
                _ => (StepState::NotStarted, EffectState::NotApplied),
            };
            DiagnosisStep {
                step,
                label: label_of(step),
                state,
                effect,
                compensated: record.is_some_and(|record| record.compensated),
            }
        })
        .collect();

    let reconciliation = trace.reconciliation();
    let (reconciliation_name, completion) = match &reconciliation {
        TraceReconciliation::Open => ("open", None),
        TraceReconciliation::PendingIntent { .. } => ("pending_intent", None),
        TraceReconciliation::TerminalWithoutCompletion => ("terminal_without_completion", None),
        TraceReconciliation::Completed(state) => ("completed", Some(completion_name(state))),
        TraceReconciliation::CompletedWithoutTerminal => ("completed_without_terminal", None),
        TraceReconciliation::Invalid { .. } => ("invalid", None),
    };
    let has_fault = steps.iter().any(|step| step.state == StepState::Failed)
        || matches!(trace.completion, Some(CompletionState::Fault));
    let cause = match &reconciliation {
        TraceReconciliation::PendingIntent { .. } => StopCause::Interrupted,
        _ if has_fault => StopCause::Fault,
        TraceReconciliation::Completed(CompletionState::Cancelled) => StopCause::Cancelled,
        _ => StopCause::None,
    };

    let label_text = |step: u64| {
        label_of(step)
            .map(|label| format!("Step {step} ({label})"))
            .unwrap_or_else(|| format!("Step {step}"))
    };
    let mut next = Vec::new();
    match &reconciliation {
        TraceReconciliation::PendingIntent { step, .. } => next.push(NextAction {
            action: NextActionKind::ConfirmExternal,
            step: Some(*step),
            reason: format!(
                "{} started and has no recorded result; whether its effect ran is unknown.",
                label_text(*step)
            ),
            rerun_safe: Some(
                label_of(*step).is_some_and(|label| options.rerun_safe.contains(&label)),
            ),
        }),
        TraceReconciliation::Open => next.push(NextAction {
            action: NextActionKind::RerunTrace,
            step: None,
            reason: "No effect is open and no terminal is recorded; running the trace again with its recorded input continues it.".into(),
            rerun_safe: None,
        }),
        TraceReconciliation::TerminalWithoutCompletion => next.push(NextAction {
            action: NextActionKind::Complete,
            step: None,
            reason: "The terminal event is recorded but completion is not; record completion.".into(),
            rerun_safe: None,
        }),
        TraceReconciliation::CompletedWithoutTerminal | TraceReconciliation::Invalid { .. } => {
            next.push(NextAction {
                action: NextActionKind::Investigate,
                step: None,
                reason: "The stored history does not follow the current format; the runtime refuses to run it.".into(),
                rerun_safe: None,
            })
        }
        _ => {}
    }
    if has_fault && cause == StopCause::Fault {
        let step = steps
            .iter()
            .find(|step| step.state == StepState::Failed)
            .map(|step| step.step);
        next.push(NextAction {
            action: NextActionKind::ReviewFault,
            step,
            reason: "The run ended in a recorded fault; whether it is permanent or an unknown result is application data (see `fault`). Decide between failing and compensating.".into(),
            rerun_safe: None,
        });
    }

    Diagnosis {
        kind: DIAGNOSIS_KIND.into(),
        trace_id: trace.trace_id.clone(),
        circuit: trace.circuit.clone(),
        schematic_version: trace.schematic_version.clone(),
        schematic_match,
        revision: trace.events.len() as u64,
        last_event_ms: trace.events.last().map(|event| event.timestamp_ms),
        reconciliation: reconciliation_name.into(),
        completion: completion.map(str::to_owned),
        steps,
        cause,
        fault: options.include_fault.then_some(fault_payload).flatten(),
        next,
    }
}
