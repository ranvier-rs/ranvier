//! # Axon: Executable Decision Tree
//!
//! The `Axon` is the **runtime execution path** of a Typed Decision Tree.
//! It functions as a reusable Typed Decision flow (Axon<In, Out, E>).
//!
//! ## Design Philosophy
//!
//! * **Axon flows, Schematic shows**: Axon executes; Schematic describes
//! * **Builder pattern**: `Axon::start().then().then()`
//! * **Schematic extraction**: Every Axon carries its structural metadata
//!
//! "Axon is the flowing thing, Schematic is the visible thing."

use crate::persistence::{
    CompensationAutoTrigger, CompensationContext, CompensationHandle,
    CompensationIdempotencyHandle, CompensationRetryPolicy, CompletionState,
    PersistenceAutoComplete, PersistenceEnvelope, PersistenceHandle, PersistenceTraceId,
};
#[cfg(feature = "inspector")]
use async_trait::async_trait;
use ranvier_core::bus::Bus;
use ranvier_core::cancellation::CancellationContext;
#[allow(deprecated)]
use ranvier_core::cluster::DistributedLock;
use ranvier_core::event::{DlqPolicy, DlqSink};
use ranvier_core::outcome::Outcome;
use ranvier_core::policy::DynamicPolicy;
use ranvier_core::saga::{SagaPolicy, SagaStack};
use ranvier_core::schematic::{BusCapabilitySchema, Schematic};
use ranvier_core::telemetry::AuditLogger;
#[cfg(feature = "inspector")]
use ranvier_core::telemetry::InterventionEvent;
use ranvier_core::timeline::{Timeline, TimelineEvent};
use ranvier_core::transition::Transition;

#[cfg(feature = "inspector")]
use serde::{Serialize, de::DeserializeOwned};
#[cfg(feature = "inspector")]
use serde_json::Value;
use std::any::type_name;
use std::ffi::OsString;
use std::fs;
use std::future::Future;

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::Instrument;

/// Configuration for Execution Mode.
#[derive(Clone)]
#[allow(deprecated)]
pub enum ExecutionMode {
    /// Normal, unpartitioned local execution.
    Local,
    /// Singleton execution, ensures only one instance runs across the entire cluster.
    #[deprecated(
        since = "0.53.0",
        note = "Singleton execution is deprecated since 0.53.0 with the `cluster` module and will be removed after the deprecation window. See the 0.53.0 CHANGELOG."
    )]
    Singleton {
        lock_key: String,
        ttl_ms: u64,
        lock_provider: Arc<dyn DistributedLock>,
    },
}

/// Strategy for parallel step execution.
///
/// Controls how the Axon handles faults during parallel branch execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelStrategy {
    /// All parallel steps must succeed; if any faults, return the first fault.
    AllMustSucceed,
    /// Continue even if some steps fail; return first successful result.
    /// If all branches fault, returns the first fault.
    AnyCanFail,
}

/// Bus context policy for parallel branch execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelBusPolicy {
    /// Preserve the 0.51.x behavior: each branch receives an empty Bus.
    Isolated,
    /// Inherit only parent entries explicitly marked as shared. Inherited
    /// entries are read-only and branch-local writes are discarded at FanIn.
    InheritShared,
}

/// Terminal result of an opt-in cancellation-aware Axon execution.
///
/// Domain control flow remains represented by [`Outcome`]. Cancellation is a
/// separate infrastructure terminal so existing exhaustive `Outcome` matches
/// retain source compatibility.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "terminal", content = "value", rename_all = "snake_case")]
pub enum ExecutionTerminal<Out, E> {
    /// The Axon reached an ordinary domain outcome.
    Outcome(Outcome<Out, E>),
    /// Cooperative cancellation won before the ordinary outcome completed.
    Cancelled(CancellationContext),
}

/// Type alias for async boxed futures used in Axon execution.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Executor type for Axon steps.
/// Now takes an input state `In`, a resource bundle `Res`, and returns an `Outcome<Out, E>`.
/// Must be Send + Sync to be reusable across threads and clones.
pub type Executor<In, Out, E, Res> =
    Arc<dyn for<'a> Fn(In, &'a Res, &'a mut Bus) -> BoxFuture<'a, Outcome<Out, E>> + Send + Sync>;

/// Manual intervention jump command injected into the Bus.
#[derive(Debug, Clone)]
pub struct ManualJump {
    pub target_node: String,
    pub payload_override: Option<serde_json::Value>,
}

/// Start step index for resumption, injected into the Bus.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StartStep(pub(crate) u64);

/// Persisted state for resumption, injected into the Bus.
#[derive(Debug, Clone)]
pub(crate) struct ResumptionState {
    pub(crate) payload: Option<serde_json::Value>,
}

/// Helper to extract a readable type name from a type.
fn type_name_of<T: ?Sized>() -> String {
    let full = type_name::<T>();
    full.split("::").last().unwrap_or(full).to_string()
}

/// The Axon Builder and Runtime.
///
/// `Axon` represents an executable decision tree.
/// It is reusable and thread-safe.
///
/// ## Example
///
/// ```rust
/// use ranvier_core::prelude::*;
/// use ranvier_runtime::{Axon, ExecutionReport};
/// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
/// let axon = Axon::<u32, u32, String>::new("increment")
///     .then_fn("add-one", |input, _bus| Outcome::next(input + 1));
///
/// // Reuse the same engine with independent request buses.
/// let mut bus1 = Bus::new();
/// let mut bus2 = Bus::new();
/// let res1 = axon.execute(10, &(), &mut bus1).await;
/// let res2 = axon.execute(20, &(), &mut bus2).await;
/// assert!(matches!(res1, ExecutionReport::Unpersisted { result: Outcome::Next(11), .. }));
/// assert!(matches!(res2, ExecutionReport::Unpersisted { result: Outcome::Next(21), .. }));
/// # });
/// ```
pub struct Axon<In, Out, E, Res = ()> {
    /// The static structure (for visualization/analysis). Executions share it;
    /// change it with [`Arc::make_mut`].
    pub schematic: Arc<Schematic>,
    /// The runtime executor
    pub(crate) executor: Executor<In, Out, E, Res>,
    /// How this Axon is executed across the cluster
    pub execution_mode: ExecutionMode,
    /// Optional persistence store for state inspection
    pub persistence_store: Option<Arc<dyn crate::persistence::PersistenceStore>>,
    /// Optional audit logger for durable intervention records.
    pub audit_sink: Option<Arc<dyn AuditLogger>>,
    /// Optional dead-letter queue sink for storing failed events
    pub dlq_sink: Option<Arc<dyn DlqSink>>,
    /// Policy for handling event failures
    pub dlq_policy: DlqPolicy,
    /// Optional dynamic (hot-reloadable) DLQ policy — takes precedence over static `dlq_policy`
    pub dynamic_dlq_policy: Option<DynamicPolicy<DlqPolicy>>,
    /// Policy for automated saga compensation
    pub saga_policy: SagaPolicy,
    /// Optional dynamic (hot-reloadable) Saga policy — takes precedence over static `saga_policy`
    pub dynamic_saga_policy: Option<DynamicPolicy<SagaPolicy>>,
    /// Registry for Saga compensation handlers
    pub saga_compensation_registry:
        Arc<std::sync::RwLock<ranvier_core::saga::SagaCompensationRegistry<E, Res>>>,
    /// Optional IAM handle for identity verification at the Schematic boundary
    pub iam_handle: Option<ranvier_core::iam::IamHandle>,
}

/// Schematic export request derived from command-line args/env.
#[derive(Debug, Clone)]
pub struct SchematicExportRequest {
    /// Optional output file path. If omitted, schematic is written to stdout.
    pub output: Option<PathBuf>,
}

impl<In, Out, E, Res> Clone for Axon<In, Out, E, Res> {
    fn clone(&self) -> Self {
        Self {
            schematic: self.schematic.clone(),
            executor: self.executor.clone(),
            execution_mode: self.execution_mode.clone(),
            persistence_store: self.persistence_store.clone(),
            audit_sink: self.audit_sink.clone(),
            dlq_sink: self.dlq_sink.clone(),
            dlq_policy: self.dlq_policy.clone(),
            dynamic_dlq_policy: self.dynamic_dlq_policy.clone(),
            saga_policy: self.saga_policy.clone(),
            dynamic_saga_policy: self.dynamic_saga_policy.clone(),
            saga_compensation_registry: self.saga_compensation_registry.clone(),
            iam_handle: self.iam_handle.clone(),
        }
    }
}

mod builder;
mod executor;
mod parallel;

#[cfg(feature = "inspector")]
#[async_trait]
impl<In, Out, E, Res> ranvier_inspector::StateInspector for Axon<In, Out, E, Res>
where
    In: Send + Sync + Serialize + DeserializeOwned + 'static,
    Out: Send + Sync + Serialize + DeserializeOwned + 'static,
    E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
    Res: Send + Sync + 'static,
{
    async fn get_state(
        &self,
        trace_id: &str,
    ) -> Result<ranvier_inspector::StateSnapshot, ranvier_inspector::StateQueryError> {
        use crate::persistence::{CompletionState, TraceReconciliation};
        use ranvier_inspector::{
            StateCompletion, StateQueryError, StateReconciliation, StateSnapshot,
        };

        let store = self
            .persistence_store
            .as_ref()
            .ok_or(StateQueryError::NotConfigured)?;
        let trace = store
            .load(trace_id)
            .await
            .map_err(|error| StateQueryError::StoreUnavailable {
                reason: error.to_string(),
            })?
            .ok_or(StateQueryError::NotFound)?;
        // The same revision an intervention binds to (`expected_event_sequence`).
        let revision = trace.events.len() as u64;
        let reconciliation = match trace.reconciliation() {
            TraceReconciliation::Open => StateReconciliation::Open,
            TraceReconciliation::PendingIntent {
                event_sequence,
                step,
                node_id,
            } => StateReconciliation::PendingIntent {
                event_sequence,
                step,
                node_id,
            },
            TraceReconciliation::TerminalWithoutCompletion => {
                StateReconciliation::TerminalWithoutCompletion
            }
            TraceReconciliation::Completed(completion) => StateReconciliation::Completed {
                completion: match completion {
                    CompletionState::Success => StateCompletion::Success,
                    CompletionState::Fault => StateCompletion::Fault,
                    CompletionState::Cancelled => StateCompletion::Cancelled,
                    CompletionState::Compensated => StateCompletion::Compensated,
                },
            },
            TraceReconciliation::CompletedWithoutTerminal => {
                StateReconciliation::CompletedWithoutTerminal
            }
            TraceReconciliation::Invalid { reason } => {
                tracing::warn!(trace_id = %trace_id, reason = %reason, "stored trace history is invalid");
                StateReconciliation::Invalid
            }
        };
        let trace = serde_json::to_value(&trace).map_err(|error| StateQueryError::Invalid {
            reason: error.to_string(),
        })?;
        Ok(StateSnapshot::new(revision, reconciliation, trace))
    }

    async fn list_open(
        &self,
        request: &ranvier_inspector::OpenTraceRequest,
    ) -> Result<Value, ranvier_inspector::StateQueryError> {
        use ranvier_inspector::StateQueryError;
        let store = self
            .persistence_store
            .as_ref()
            .ok_or(StateQueryError::NotConfigured)?;
        // One Inspector serves one Axon, so the list is that circuit's.
        let mut query =
            crate::persistence::OpenTraceQuery::new().with_circuit(self.schematic.name.clone());
        query.older_than_ms = request.older_than_ms;
        query.limit = request.limit;
        query.cursor = request.cursor.clone();
        let page = store.list_open(query).await.map_err(|error| {
            if error
                .downcast_ref::<crate::persistence::ListOpenUnsupported>()
                .is_some()
            {
                StateQueryError::ListUnsupported
            } else {
                StateQueryError::StoreUnavailable {
                    reason: error.to_string(),
                }
            }
        })?;
        serde_json::to_value(page).map_err(|error| StateQueryError::Invalid {
            reason: error.to_string(),
        })
    }

    async fn diagnose(
        &self,
        trace_id: &str,
        request: &ranvier_inspector::DiagnoseRequest,
    ) -> Result<Value, ranvier_inspector::StateQueryError> {
        use ranvier_inspector::StateQueryError;
        let store = self
            .persistence_store
            .as_ref()
            .ok_or(StateQueryError::NotConfigured)?;
        let trace = store
            .load(trace_id)
            .await
            .map_err(|error| StateQueryError::StoreUnavailable {
                reason: error.to_string(),
            })?
            .ok_or(StateQueryError::NotFound)?;
        let mut options = crate::diagnosis::DiagnosisOptions::new();
        options.include_fault = request.include_fault;
        options.rerun_safe = request.rerun_safe.iter().cloned().collect();
        let diagnosis = crate::diagnosis::diagnose(&trace, &self.schematic, &options);
        serde_json::to_value(diagnosis).map_err(|error| StateQueryError::Invalid {
            reason: error.to_string(),
        })
    }

    async fn force_resume(
        &self,
        trace_id: &str,
        target_node: &str,
        payload_override: Option<Value>,
        expected_revision: Option<u64>,
    ) -> Result<u64, ranvier_inspector::InterventionError> {
        self.force_resume_as(
            trace_id,
            target_node,
            payload_override,
            expected_revision,
            None,
        )
        .await
    }

    async fn act(
        &self,
        trace_id: &str,
        request: &ranvier_inspector::ActionRequest,
    ) -> Result<Value, ranvier_inspector::ActionError> {
        use crate::persistence::{
            OperatorBatchUnsupported, PersistenceConflict, PersistenceConflictKind,
        };
        use ranvier_inspector::ActionError;

        let store = self
            .persistence_store
            .as_ref()
            .ok_or(ActionError::NotConfigured)?;
        let action: crate::operator_action::OperatorAction =
            serde_json::from_value(request.action.clone()).map_err(|error| {
                ActionError::InvalidAction {
                    message: error.to_string(),
                }
            })?;
        let trace = store
            .load(trace_id)
            .await
            .map_err(|error| ActionError::StoreUnavailable {
                reason: error.to_string(),
            })?
            .ok_or(ActionError::NotFound)?;
        let actual = trace.events.len() as u64;
        if request.expected_revision != actual {
            return Err(ActionError::StaleRevision {
                expected: request.expected_revision,
                actual,
            });
        }
        let rerun_safe = request.rerun_safe.iter().cloned().collect();
        let plan = crate::operator_action::plan_operator_action(
            &trace,
            &self.schematic,
            &action,
            request.operator.as_deref(),
            &rerun_safe,
            now_ms(),
        )
        .map_err(|error| match error.code {
            "invalid_action_input" => ActionError::InvalidAction {
                message: error.message,
            },
            _ => ActionError::NotApplicable {
                message: error.message,
            },
        })?;

        if !request.dry_run {
            if let Err(error) = store
                .apply_operator_batch(trace_id, plan.batch.clone())
                .await
            {
                return Err(
                    if error.downcast_ref::<OperatorBatchUnsupported>().is_some() {
                        ActionError::Unsupported
                    } else {
                        match error.downcast_ref::<PersistenceConflict>().map(|c| &c.kind) {
                            Some(PersistenceConflictKind::StaleRevision { expected, actual }) => {
                                ActionError::StaleRevision {
                                    expected: *expected,
                                    actual: *actual,
                                }
                            }
                            Some(_) => ActionError::ConcurrentUpdate,
                            None => ActionError::StoreUnavailable {
                                reason: error.to_string(),
                            },
                        }
                    },
                );
            }
            if let Some(sink) = self.audit_sink.as_ref() {
                let event = InterventionEvent::OperatorAction {
                    workflow_id: trace_id.to_string(),
                    action: plan.action.to_string(),
                    revision: actual,
                    timestamp: ranvier_core::timestamp::now(),
                    operator: request
                        .operator
                        .clone()
                        .unwrap_or_else(|| "Inspector".to_string()),
                    approver: request.approver.clone(),
                    reason: request.reason.clone(),
                };
                if let Err(error) = sink.log_intervention(event).await {
                    tracing::warn!(trace_id = %trace_id, error = %error, "operator action audit failed");
                }
            }
            tracing::info!(trace_id = %trace_id, action = plan.action, revision = actual, "Operator action written");
        }

        let mut value =
            serde_json::to_value(&plan).map_err(|error| ActionError::InvalidAction {
                message: error.to_string(),
            })?;
        value["kind"] = "inspector.action.v1".into();
        value["applied"] = (!request.dry_run).into();
        value["revision"] = plan.batch.resulting_revision().into();
        value["requested_by"] = request.operator.clone().into();
        value["approved_by"] = request.approver.clone().into();
        Ok(value)
    }

    async fn force_resume_as(
        &self,
        trace_id: &str,
        target_node: &str,
        payload_override: Option<Value>,
        expected_revision: Option<u64>,
        operator: Option<&str>,
    ) -> Result<u64, ranvier_inspector::InterventionError> {
        use crate::persistence::{PersistenceConflict, PersistenceConflictKind};
        use ranvier_inspector::InterventionError;

        let store = self
            .persistence_store
            .as_ref()
            .ok_or(InterventionError::NotConfigured)?;

        let current = store
            .load(trace_id)
            .await
            .map_err(|error| InterventionError::StoreUnavailable {
                reason: error.to_string(),
            })?
            .ok_or(InterventionError::NotFound)?
            .events
            .len() as u64;
        // Bind the jump to the revision the caller observed (or, without one,
        // to the revision observed now). The store rejects it if another
        // writer advanced the trace before it is saved.
        let revision = expected_revision.unwrap_or(current);
        if revision != current {
            return Err(InterventionError::StaleRevision {
                expected: revision,
                actual: current,
            });
        }
        let intervention = crate::persistence::Intervention {
            target_node: target_node.to_string(),
            payload_override,
            timestamp_ms: now_ms(),
            expected_event_sequence: revision,
            operator: operator.map(str::to_owned),
        };

        if let Err(error) = store.save_intervention(trace_id, intervention).await {
            return Err(
                match error.downcast_ref::<PersistenceConflict>().map(|c| &c.kind) {
                    Some(PersistenceConflictKind::StaleRevision { expected, actual }) => {
                        InterventionError::StaleRevision {
                            expected: *expected,
                            actual: *actual,
                        }
                    }
                    Some(
                        PersistenceConflictKind::Terminal | PersistenceConflictKind::Completed,
                    ) => InterventionError::TraceFinished,
                    Some(PersistenceConflictKind::InterventionExists { revision }) => {
                        InterventionError::AlreadyBound {
                            revision: *revision,
                        }
                    }
                    Some(_) => InterventionError::ConcurrentUpdate,
                    None => InterventionError::StoreUnavailable {
                        reason: error.to_string(),
                    },
                },
            );
        }

        if let Some(sink) = self.audit_sink.as_ref() {
            let event = InterventionEvent::ForceResume {
                workflow_id: trace_id.to_string(),
                node_id: target_node.to_string(),
                timestamp: ranvier_core::timestamp::now(),
                operator: operator.unwrap_or("Inspector").to_string(),
                reason: None,
            };

            let _ = sink.log_intervention(event).await;
        }

        tracing::info!(trace_id = %trace_id, target_node = %target_node, revision, "Intervention recorded via Inspector");
        Ok(revision)
    }
}

fn schematic_export_request_from_process() -> Option<SchematicExportRequest> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut enabled = env_flag_is_true("RANVIER_SCHEMATIC");
    let mut output = std::env::var_os("RANVIER_SCHEMATIC_OUTPUT").map(PathBuf::from);

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].to_string_lossy();

        if arg == "--schematic" {
            enabled = true;
            i += 1;
            continue;
        }

        if arg == "--schematic-output" || arg == "--output" {
            if let Some(next) = args.get(i + 1) {
                output = Some(PathBuf::from(next));
                i += 2;
                continue;
            }
        } else if let Some(value) = arg.strip_prefix("--schematic-output=") {
            output = Some(PathBuf::from(value));
        } else if let Some(value) = arg.strip_prefix("--output=") {
            output = Some(PathBuf::from(value));
        }

        i += 1;
    }

    if enabled {
        Some(SchematicExportRequest { output })
    } else {
        None
    }
}

fn env_flag_is_true(key: &str) -> bool {
    match std::env::var(key) {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"),
        Err(_) => false,
    }
}

#[cfg(feature = "inspector")]
fn inspector_enabled_from_env() -> bool {
    let raw = std::env::var("RANVIER_INSPECTOR").ok();
    inspector_enabled_from_value(raw.as_deref())
}

#[cfg(any(test, feature = "inspector"))]
fn inspector_enabled_from_value(value: Option<&str>) -> bool {
    match value {
        Some(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"),
        None => true,
    }
}

#[cfg(feature = "inspector")]
fn inspector_dev_mode_from_env() -> bool {
    let raw = std::env::var("RANVIER_MODE").ok();
    inspector_dev_mode_from_value(raw.as_deref())
}

#[cfg(any(test, feature = "inspector"))]
fn inspector_dev_mode_from_value(value: Option<&str>) -> bool {
    !matches!(
        value.map(|v| v.to_ascii_lowercase()),
        Some(mode) if mode == "prod" || mode == "production"
    )
}

fn maybe_export_timeline<Out, E>(bus: &mut Bus, outcome: &Outcome<Out, E>) {
    let path = match std::env::var("RANVIER_TIMELINE_OUTPUT") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => return,
    };

    let sampled = sampled_by_bus_id(bus.id, timeline_sample_rate());
    let policy = timeline_adaptive_policy();
    let forced = should_force_export(outcome, &policy);
    let should_export = sampled || forced;
    if !should_export {
        record_sampling_stats(false, sampled, forced, "none", &policy);
        return;
    }

    let mut timeline = bus.read::<Timeline>().cloned().unwrap_or_default();
    timeline.sort();

    let mode = std::env::var("RANVIER_TIMELINE_MODE")
        .unwrap_or_else(|_| "overwrite".to_string())
        .to_ascii_lowercase();

    if let Err(err) = write_timeline_with_policy(&path, &mode, timeline) {
        tracing::warn!(
            "Failed to persist timeline file {} (mode={}): {}",
            path,
            mode,
            err
        );
        record_sampling_stats(false, sampled, forced, &mode, &policy);
    } else {
        record_sampling_stats(true, sampled, forced, &mode, &policy);
    }
}

fn extract_panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn outcome_type_name<Out, E>(outcome: &Outcome<Out, E>) -> String {
    match outcome {
        Outcome::Next(_) => "Next".to_string(),
        Outcome::Branch(id, _) => format!("Branch:{}", id),
        Outcome::Jump(id, _) => format!("Jump:{}", id),
        Outcome::Emit(event_type, _) => format!("Emit:{}", event_type),
        Outcome::Fault(_) => "Fault".to_string(),
    }
}

fn outcome_kind_name<Out, E>(outcome: &Outcome<Out, E>) -> &'static str {
    match outcome {
        Outcome::Next(_) => "Next",
        Outcome::Branch(_, _) => "Branch",
        Outcome::Jump(_, _) => "Jump",
        Outcome::Emit(_, _) => "Emit",
        Outcome::Fault(_) => "Fault",
    }
}

fn outcome_target<Out, E>(outcome: &Outcome<Out, E>) -> Option<String> {
    match outcome {
        Outcome::Branch(branch_id, _) => Some(branch_id.clone()),
        Outcome::Jump(node_id, _) => Some(node_id.to_string()),
        Outcome::Emit(event_type, _) => Some(event_type.clone()),
        Outcome::Next(_) | Outcome::Fault(_) => None,
    }
}

/// Invocation-local request from stream initialization: when this exact prefix
/// Axon ends in `Next`, it must not write Terminal or completion, because the
/// stream node's Intent/Result follow in the same trace. The address binds the
/// request to one graph so nested child executions never consume it.
#[cfg(feature = "streaming")]
#[derive(Clone, Copy)]
pub(crate) struct DeferStreamTerminal(pub(crate) usize);

fn completion_from_outcome<Out, E>(outcome: &Outcome<Out, E>) -> CompletionState {
    match outcome {
        Outcome::Fault(_) => CompletionState::Fault,
        _ => CompletionState::Success,
    }
}

fn persistence_trace_id(bus: &Bus) -> String {
    if let Some(explicit) = bus.read::<PersistenceTraceId>() {
        explicit.0.clone()
    } else if let Some(invocation) = bus.read::<crate::execution_observation::InvocationTrace>() {
        invocation.0.clone()
    } else {
        format!("{}:{}", bus.id, now_ms())
    }
}

/// The trace id when the caller fixed one ([`PersistenceTraceId`] or the
/// invocation trace). `None` when [`persistence_trace_id`] would make up a new
/// id on every call, so it could not be shared with observers.
fn stable_trace_id(bus: &Bus) -> Option<String> {
    bus.read::<PersistenceTraceId>()
        .map(|explicit| explicit.0.clone())
        .or_else(|| {
            bus.read::<crate::execution_observation::InvocationTrace>()
                .map(|invocation| invocation.0.clone())
        })
}

fn persistence_auto_complete(bus: &Bus) -> bool {
    bus.read::<PersistenceAutoComplete>()
        .map(|v| v.0)
        .unwrap_or(true)
}

fn compensation_auto_trigger(bus: &Bus) -> bool {
    bus.read::<CompensationAutoTrigger>()
        .map(|v| v.0)
        .unwrap_or(true)
}

fn compensation_retry_policy(bus: &Bus) -> CompensationRetryPolicy {
    bus.read::<CompensationRetryPolicy>()
        .copied()
        .unwrap_or_default()
}

/// Unwrap the Outcome enum layer from a persisted event payload.
///
/// Events serialize the full
/// Outcome enum, e.g. `{"Next": {"order_id": "1001", ...}}`. The resumption
/// handler expects the raw inner value, so we extract it here.
/// Decode the stored checkpoint of the resumed node. A missing or incompatible
/// payload blocks the effect for reconciliation instead of falling back to
/// caller input (D-RESUME).
pub(crate) fn resume_checkpoint<T: serde::de::DeserializeOwned>(bus: &Bus) -> Option<T> {
    let state = bus
        .read::<ResumptionState>()
        .and_then(|resumption| resumption.payload.clone())
        .and_then(|payload| serde_json::from_value::<T>(payload).ok());
    if state.is_none() {
        if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() {
            active.0.block(crate::PersistenceOperation::RecoveryPayload);
        }
        tracing::error!(
            operation = "resume_checkpoint_decode",
            "Stored resume checkpoint is missing or does not match the step input type"
        );
    }
    state
}

/// `Enter` payloads record the trace input, never a step checkpoint.
fn is_checkpoint_candidate(event: &crate::persistence::PersistenceEnvelope) -> bool {
    event.event_type != crate::persistence::PersistenceEventType::Enter
}

/// The output of a step, or of the join of a parallel section.
fn is_recorded_output(event: &crate::persistence::PersistenceEnvelope) -> bool {
    matches!(
        event.event_type,
        crate::persistence::PersistenceEventType::Result
            | crate::persistence::PersistenceEventType::Checkpoint
    )
}

pub(crate) fn unwrap_outcome_payload(
    payload: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    payload.map(|p| {
        p.get("Next")
            .or_else(|| p.get("Branch"))
            .or_else(|| p.get("Jump"))
            .cloned()
            .unwrap_or_else(|| p.clone())
    })
}

#[derive(Debug)]
struct RecoveryPayloadUnavailable;
impl std::fmt::Display for RecoveryPayloadUnavailable {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("persistence result payload unavailable")
    }
}
impl std::error::Error for RecoveryPayloadUnavailable {}

#[derive(Debug)]
struct UnsupportedPersistenceFormat;
impl std::fmt::Display for UnsupportedPersistenceFormat {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("unsupported persistence format or event sequence")
    }
}
impl std::error::Error for UnsupportedPersistenceFormat {}

#[derive(Debug)]
struct PendingPersistenceIntent;
impl std::fmt::Display for PendingPersistenceIntent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("persistence trace contains an unresolved effect intent")
    }
}
impl std::error::Error for PendingPersistenceIntent {}

#[derive(Debug)]
struct MissingPersistenceTerminal;
impl std::fmt::Display for MissingPersistenceTerminal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("completed persistence trace has no terminal event")
    }
}
impl std::error::Error for MissingPersistenceTerminal {}

fn has_unusable_recovery_payload(trace: &crate::persistence::PersistedTrace) -> bool {
    trace.events.iter().any(|event| {
        event.outcome_kind == "Next"
            && event
                .payload
                .as_ref()
                .is_none_or(serde_json::Value::is_null)
    })
}

/// The node is drawn in the Schematic but no step runs in its place: a
/// compensation, or the marker added by `branch`.
fn is_passed_over(schematic: &ranvier_core::schematic::Schematic, index: usize) -> bool {
    let node = &schematic.nodes[index];
    matches!(node.kind, ranvier_core::schematic::NodeKind::Synapse)
        || schematic
            .nodes
            .iter()
            .any(|other| other.compensation_node_id.as_ref() == Some(&node.id))
}

/// The step that runs behind the one recorded last: `step`, or the next one
/// that is not passed over.
pub(crate) fn continuation_step(
    schematic: &ranvier_core::schematic::Schematic,
    mut step: u64,
) -> u64 {
    while let Ok(index) = usize::try_from(step)
        && index < schematic.nodes.len()
        && is_passed_over(schematic, index)
    {
        step += 1;
    }
    step
}

/// An execution can be continued at this node. The branches of a parallel
/// section and its join are entered through the `FanOut` node only.
pub(crate) fn is_continuation_point(
    schematic: &ranvier_core::schematic::Schematic,
    step: u64,
) -> bool {
    let Some(index) = usize::try_from(step)
        .ok()
        .filter(|index| *index < schematic.nodes.len())
    else {
        return false;
    };
    let id = &schematic.nodes[index].id;
    !is_passed_over(schematic, index)
        && !schematic.edges.iter().any(|edge| {
            edge.to == *id && matches!(edge.kind, ranvier_core::schematic::EdgeType::Parallel)
        })
}

/// Input identity of a persisted trace, read once at load.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ResumeOrigin {
    /// Input recorded by the latest step-0 `Enter` (`{"input": ...}`).
    pub(crate) recorded_input: Option<serde_json::Value>,
    /// The trace holds an event other than `Enter`.
    pub(crate) has_progress: bool,
    /// W3C traceparents recorded by earlier runs' `Enter` events, oldest first.
    pub(crate) previous_traceparents: Vec<String>,
    /// The recorded result the trace ends with, of a step or of the join of a
    /// parallel section: step, node id and the serialized outcome. `None` if
    /// the last event is neither.
    pub(crate) last_result: Option<(u64, Option<String>, serde_json::Value)>,
    /// Steps whose effect is recorded and not compensated, in the order they
    /// finished.
    completed_steps: Vec<CompletedStep>,
}

/// A step with a recorded `Next`, and the input its intent recorded.
#[derive(Debug, Clone, PartialEq)]
struct CompletedStep {
    step: u64,
    node_id: String,
    input: Option<serde_json::Value>,
}

/// The steps of a trace that a Saga rollback has to undo. A step that ran again
/// counts once, with its latest input.
fn completed_steps(events: &[crate::persistence::PersistenceEnvelope]) -> Vec<CompletedStep> {
    use crate::persistence::PersistenceEventType::{Compensation, Intent, Result};
    let mut completed: Vec<CompletedStep> = Vec::new();
    let mut inputs = std::collections::HashMap::new();
    for event in events {
        let Some(node_id) = event.node_id.as_ref() else {
            continue;
        };
        match event.event_type {
            Intent => {
                inputs.insert(node_id, event.payload.as_ref());
            }
            Result if event.outcome_kind == "Next" => {
                completed.retain(|step| step.node_id != *node_id);
                completed.push(CompletedStep {
                    step: event.step,
                    node_id: node_id.clone(),
                    input: inputs.remove(node_id).flatten().cloned(),
                });
            }
            Compensation => completed.retain(|step| step.node_id != *node_id),
            _ => {}
        }
    }
    completed
}

impl ResumeOrigin {
    pub(crate) fn of(trace: &crate::persistence::PersistedTrace) -> Self {
        let recorded_input = trace
            .events
            .iter()
            .rev()
            .find(|event| {
                event.event_type == crate::persistence::PersistenceEventType::Enter
                    && event.step == 0
            })
            .and_then(|event| event.payload.as_ref())
            .and_then(|payload| payload.get("input"))
            .cloned();
        let has_progress = trace
            .events
            .iter()
            .any(|event| event.event_type != crate::persistence::PersistenceEventType::Enter);
        let previous_traceparents = trace
            .events
            .iter()
            .filter(|event| event.event_type == crate::persistence::PersistenceEventType::Enter)
            .filter_map(|event| event.payload.as_ref())
            .filter_map(|payload| payload.get("traceparent"))
            .filter_map(serde_json::Value::as_str)
            .map(str::to_owned)
            .collect();
        let last_result = trace
            .events
            .last()
            .filter(|_| trace.resumed_from_step.is_none())
            .filter(|event| is_recorded_output(event))
            .and_then(|event| Some((event.step, event.node_id.clone(), event.payload.clone()?)));
        Self {
            recorded_input,
            has_progress,
            previous_traceparents,
            last_result,
            completed_steps: completed_steps(&trace.events),
        }
    }

    /// The Saga stack an uninterrupted execution would hold when it reaches
    /// `start_step`: without it, a fault behind that step would leave the
    /// recorded effects in place. `Err` if a compensated step has no recorded
    /// input to undo it with.
    fn saga_stack(
        &self,
        schematic: &ranvier_core::schematic::Schematic,
        start_step: u64,
    ) -> Result<SagaStack, RecoveryPayloadUnavailable> {
        let mut stack = SagaStack::new();
        for done in &self.completed_steps {
            // Parallel branches are not compensated, resumed or not.
            if done.step >= start_step || !is_continuation_point(schematic, done.step) {
                continue;
            }
            let node = &schematic.nodes[done.step as usize];
            if node.id != done.node_id {
                continue;
            }
            let input = match &done.input {
                Some(input) => input.to_string().into_bytes(),
                None if node.compensation_node_id.is_none() => b"null".to_vec(),
                None => return Err(RecoveryPayloadUnavailable),
            };
            stack.push(node.id.clone(), node.label.clone(), input);
        }
        Ok(stack)
    }

    /// The outcome of an execution whose last step has a recorded result and
    /// which only lacks its terminal event. A recorded fault is not one: its
    /// compensation may not have run. `Err` if the recorded result does not
    /// have the Axon's types.
    fn finished<Out, E>(
        &self,
        schematic: &ranvier_core::schematic::Schematic,
    ) -> Result<Option<Outcome<Out, E>>, RecoveryPayloadUnavailable>
    where
        Out: serde::de::DeserializeOwned,
        E: serde::de::DeserializeOwned,
    {
        let last_step =
            (0..schematic.nodes.len()).rfind(|index| !is_passed_over(schematic, *index));
        let (Some((step, node_id, result)), Some(last_step)) =
            (self.last_result.as_ref(), last_step)
        else {
            return Ok(None);
        };
        if usize::try_from(*step) != Ok(last_step)
            || node_id.as_ref() != Some(&schematic.nodes[last_step].id)
        {
            return Ok(None);
        }
        match serde_json::from_value(result.clone()) {
            Ok(Outcome::Fault(_)) => Ok(None),
            Ok(outcome) => Ok(Some(outcome)),
            Err(_) => Err(RecoveryPayloadUnavailable),
        }
    }

    /// The caller continues the trace with the input it was started with.
    pub(crate) fn accepts(&self, caller_input: Option<&serde_json::Value>) -> bool {
        matches!((&self.recorded_input, caller_input), (Some(recorded), Some(caller)) if recorded == caller)
    }
}

/// Caller input as JSON for the step-0 `Enter` record and the resume check.
/// `None` when serialization fails or panics.
pub(crate) fn caller_input_json<In: serde::Serialize>(input: &In) -> Option<serde_json::Value> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serde_json::to_value(input)))
        .ok()
        .and_then(Result::ok)
}

/// Payload of a step-0 `Enter` event.
/// Node id derived from the circuit name, the node's position in the
/// Schematic and its role, so the same workflow built by another process (or
/// another deployment) has the same node ids. Migrations (`node_mapping`),
/// interventions and stored traces can then name nodes by id. FNV-1a 128 is
/// used because it is stable across Rust versions and needs no dependency;
/// the result is formatted as a version 8 (custom) UUID.
pub(crate) fn stable_node_id(circuit: &str, position: usize, role: &str) -> String {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013B;
    let mut hash = OFFSET;
    for byte in circuit
        .as_bytes()
        .iter()
        .chain(&[0u8])
        .chain(position.to_string().as_bytes())
        .chain(&[0u8])
        .chain(role.as_bytes())
    {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    // Version 8 (custom) and the RFC 4122 variant.
    let hash = (hash & !(0xF << 76)) | (0x8 << 76);
    let hash = (hash & !(0x3 << 62)) | (0x2 << 62);
    uuid::Uuid::from_u128(hash).to_string()
}

pub(crate) fn enter_input_payload(caller_input: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "input": caller_input })
}

/// Payload of a run's `Enter` event: the caller input (step-0 runs only) and
/// the run's W3C traceparent when a trace context provider supplied one.
/// Readers look keys up by name (`input`, `traceparent`), so 0.52 binaries
/// continue traces written with the extra key.
pub(crate) fn enter_payload(
    caller_input: Option<&serde_json::Value>,
    traceparent: Option<String>,
) -> Option<serde_json::Value> {
    let mut payload = match caller_input {
        Some(input) => enter_input_payload(input),
        None if traceparent.is_some() => serde_json::json!({}),
        None => return None,
    };
    if let (Some(traceparent), Some(object)) = (traceparent, payload.as_object_mut()) {
        object.insert("traceparent".into(), serde_json::Value::String(traceparent));
    }
    Some(payload)
}

async fn load_persistence_version(
    handle: &PersistenceHandle,
    trace_id: &str,
) -> anyhow::Result<(
    u64,
    Option<String>,
    Option<crate::persistence::Intervention>,
    Option<String>,
    Option<serde_json::Value>,
    Option<CompletionState>,
    ResumeOrigin,
)> {
    let store = handle.store();
    match store.load(trace_id).await {
        Ok(Some(trace)) => {
            if let Err(validation) = crate::persistence::validate_persisted_trace(&trace) {
                return Err(match validation {
                    crate::persistence::TraceValidationError::UnsupportedFormat => {
                        UnsupportedPersistenceFormat.into()
                    }
                    crate::persistence::TraceValidationError::PendingIntent => {
                        PendingPersistenceIntent.into()
                    }
                    crate::persistence::TraceValidationError::MissingTerminal => {
                        MissingPersistenceTerminal.into()
                    }
                });
            }
            handle.set_next_event_sequence(u64::try_from(trace.events.len())?);
            // The historical serialization-error fallback stored bare null,
            // whereas a valid nullable Next is encoded as {"Next": null}.
            // No automatic resume can infer the lost typed result. Preserve
            // the trace for explicit reconciliation instead of using new input.
            if has_unusable_recovery_payload(&trace) {
                return Err(RecoveryPayloadUnavailable.into());
            }
            let (next_step, last_node_id, last_payload) = if let Some(resume_from_step) =
                trace.resumed_from_step
            {
                let anchor_event = trace
                    .events
                    .iter()
                    .rev()
                    .filter(|event| is_checkpoint_candidate(event))
                    .find(|event| {
                        event.step <= resume_from_step
                            && event.outcome_kind == "Next"
                            && event.payload.is_some()
                    })
                    .or_else(|| {
                        trace.events.iter().rev().find(|event| {
                            is_checkpoint_candidate(event)
                                && event.step <= resume_from_step
                                && event.outcome_kind != "Fault"
                                && event.payload.is_some()
                        })
                    })
                    .or_else(|| {
                        trace.events.iter().rev().find(|event| {
                            is_checkpoint_candidate(event)
                                && event.step <= resume_from_step
                                && event.payload.is_some()
                        })
                    })
                    .or_else(|| trace.events.last());

                (
                    resume_from_step.saturating_add(1),
                    anchor_event.and_then(|event| event.node_id.clone()),
                    anchor_event
                        .filter(|event| is_checkpoint_candidate(event))
                        .and_then(|event| unwrap_outcome_payload(event.payload.as_ref())),
                )
            } else {
                // Only a recorded `Next` is the input of the step behind
                // it. A fault or a branch ended the execution there.
                let last_event = trace.events.last();
                (
                    last_event
                        .map(|event| event.step.saturating_add(1))
                        .unwrap_or(0),
                    last_event.and_then(|event| event.node_id.clone()),
                    last_event
                        .filter(|event| is_recorded_output(event) && event.outcome_kind == "Next")
                        .and_then(|event| unwrap_outcome_payload(event.payload.as_ref())),
                )
            };

            let origin = ResumeOrigin::of(&trace);
            // Only an intervention bound to the current revision applies; an
            // applied one is consumed by the events its run appends.
            let intervention = trace.pending_intervention().cloned();
            Ok((
                next_step,
                Some(trace.schematic_version),
                intervention,
                last_node_id,
                last_payload,
                trace.completion,
                origin,
            ))
        }
        Ok(None) => {
            handle.set_next_event_sequence(0);
            Ok((0, None, None, None, None, None, ResumeOrigin::default()))
        }
        Err(_) => {
            tracing::warn!(
                trace_id = %trace_id,
                store_operation = "load",
                "Failed to load persistence trace; execution cannot resume"
            );
            Err(anyhow::anyhow!("persistence load unconfirmed"))
        }
    }
}

// Invocation-local retry ownership; never stored in shared/nested Bus state.
#[derive(Clone, Copy)]
enum NodeRetryOwner {
    Runtime,
    Explicit {
        final_attempt: bool,
        invocations: u64,
    },
}

/// Record and confirm the input to one effectful transition before invoking it.
/// No configured store preserves legacy execution behavior, but a configured
/// store is a hard precondition for the effect.
/// Records an interrupted effect when a step future is dropped after its
/// intent was acknowledged and before its result write starts, for example
/// by `then_with_timeout`. The execution then stops like a lost result
/// acknowledgement: no DLQ, compensation or terminal history. Cancellation is
/// left to `finish_cancellation`, which finds the open intent on reload.
struct EffectResultGuard {
    observation: Option<Arc<crate::execution_observation::Observation>>,
    token: Option<ranvier_core::cancellation::CancellationToken>,
}

impl EffectResultGuard {
    fn arm(bus: &Bus) -> Self {
        let observation = bus
            .read::<PersistenceHandle>()
            .and(bus.read::<crate::execution_observation::ActiveObservation>())
            .map(|active| active.0.clone());
        Self {
            observation,
            token: bus.cancellation_token().cloned(),
        }
    }

    fn disarm(&mut self) {
        self.observation = None;
    }
}

impl Drop for EffectResultGuard {
    fn drop(&mut self) {
        let Some(observation) = self.observation.take() else {
            return;
        };
        if std::thread::panicking()
            || self
                .token
                .as_ref()
                .is_some_and(ranvier_core::cancellation::CancellationToken::is_cancelled)
        {
            return;
        }
        observation.effect_interrupted();
    }
}

async fn persist_effect_intent<In: serde::Serialize>(
    state: &In,
    bus: &Bus,
    node_id: &str,
    step_idx: u64,
) -> bool {
    persist_effect_intent_sequence(state, bus, node_id, step_idx)
        .await
        .is_ok()
}

/// Like [`persist_effect_intent`], but also returns the acknowledged intent's
/// `event_sequence`: `Ok(None)` when no trace store is configured, `Err(())`
/// when the effect must not start.
async fn persist_effect_intent_sequence<In: serde::Serialize>(
    state: &In,
    bus: &Bus,
    node_id: &str,
    step_idx: u64,
) -> Result<Option<u64>, ()> {
    let Some(handle) = bus.read::<PersistenceHandle>() else {
        return Ok(None);
    };
    let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() else {
        return Err(());
    };
    let payload = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        serde_json::to_value(state)
    })) {
        Ok(Ok(payload)) => payload,
        Ok(Err(_)) | Err(_) => {
            active.0.block(crate::PersistenceOperation::Intent);
            return Err(());
        }
    };
    let (circuit, version) = bus
        .read::<ranvier_core::schematic::Schematic>()
        .map(|schematic| {
            (
                schematic.name.clone(),
                schematic.effective_version().to_owned(),
            )
        })
        .unwrap_or_default();
    let trace_id = persistence_trace_id(bus);
    let event_type = crate::persistence::persistence_event_type_for("Intent", Some(node_id));
    let (confirmation, event_sequence) = persist_execution_event_with_type(
        handle,
        &trace_id,
        &circuit,
        &version,
        step_idx,
        Some(node_id.to_string()),
        "Intent",
        Some(payload),
        event_type,
        JournalWrite::Now,
    )
    .await;
    if confirmation == crate::execution_report::StoreConfirmation::Confirmed {
        Ok(Some(event_sequence))
    } else {
        active.0.block(crate::PersistenceOperation::Intent);
        Err(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_this_step<In, Out, E, Res>(
    trans: &(impl Transition<In, Out, Resources = Res, Error = E> + Clone + 'static),
    state: In,
    res: &Res,
    bus: &mut Bus,
    node_id: &str,
    node_label: &str,
    bus_policy: &Option<ranvier_core::bus::BusAccessPolicy>,
    step_idx: u64,
    retry_owner: NodeRetryOwner,
) -> Outcome<Out, E>
where
    In: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    Out: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    E: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + Send + Sync + 'static,
    Res: Send + Sync + 'static,
{
    if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() {
        if active.0.is_blocked() {
            return Outcome::emit("execution.persistence.effect_blocked", None);
        }
        if active.0.has_unconfirmed_result_write() {
            return Outcome::emit("execution.persistence.result_unconfirmed", None);
        }
    }
    let label = trans.label();
    let res_type = std::any::type_name::<Res>()
        .split("::")
        .last()
        .unwrap_or("unknown");

    let enter_ts = now_ms();
    if let Some(timeline) = bus.read_mut::<Timeline>() {
        timeline.push(TimelineEvent::NodeEnter {
            node_id: node_id.to_string(),
            node_label: node_label.to_string(),
            timestamp: enter_ts,
        });
    }

    // Check DLQ retry policy and pre-serialize state for potential retries
    let dlq_retry_config = bus.read::<DlqPolicy>().and_then(|p| {
        if !matches!(retry_owner, NodeRetryOwner::Runtime) {
            return None;
        }
        if let DlqPolicy::RetryThenDlq {
            max_attempts,
            backoff_ms,
        } = p
        {
            Some(((*max_attempts).max(1), *backoff_ms))
        } else {
            None
        }
    });
    let retry_state_snapshot = if dlq_retry_config.is_some() {
        serde_json::to_value(&state).ok()
    } else {
        None
    };

    // State capture for Saga - SERIALIZE BEFORE CONSUMPTION
    let saga_snapshot = if let Some(SagaPolicy::Enabled) = bus.read::<SagaPolicy>() {
        Some(serde_json::to_vec(&state).unwrap_or_default())
    } else {
        None
    };

    let node_span = tracing::info_span!(
        "Node",
        ranvier.node = %label,
        ranvier.resource_type = %res_type,
        ranvier.step = step_idx,
        ranvier.compensation = false,
        ranvier.outcome_kind = tracing::field::Empty,
        ranvier.outcome_target = tracing::field::Empty
    );
    let started = std::time::Instant::now();
    if !persist_effect_intent(&state, bus, node_id, step_idx).await {
        return Outcome::emit("execution.persistence.intent_unconfirmed", None);
    }
    let mut effect_guard = EffectResultGuard::arm(bus);
    if let Some(observation) = bus.read::<crate::execution_observation::ActiveObservation>() {
        observation.0.effect_at(&label);
    }
    bus.set_access_policy(label.clone(), bus_policy.clone());
    let result = trans
        .run(state, res, bus)
        .instrument(node_span.clone())
        .await;
    bus.clear_access_policy();

    let mut executed_attempts = 1;
    // DLQ Retry loop: if first attempt faulted and RetryThenDlq is configured,
    // retry with exponential backoff before giving up.
    let result = if let Outcome::Fault(_) = &result {
        if let (Some((max_attempts, backoff_ms)), Some(snapshot)) =
            (dlq_retry_config, &retry_state_snapshot)
        {
            let mut final_result = result;
            // attempt 1 already done; retry from 2..=max_attempts
            for attempt in 2..=max_attempts {
                // A configured retry is not an invocation until typed input can
                // be restored. Preserve the original fault without fake waits.
                let Ok(retry_state) = serde_json::from_value::<In>(snapshot.clone()) else {
                    break;
                };
                let delay = backoff_ms.saturating_mul(2u64.saturating_pow(attempt - 2));

                tracing::info!(
                    ranvier.node = %label,
                    attempt = attempt,
                    max_attempts = max_attempts,
                    backoff_ms = delay,
                    "Retrying faulted node"
                );

                if let Some(timeline) = bus.read_mut::<Timeline>() {
                    timeline.push(TimelineEvent::NodeRetry {
                        node_id: node_id.to_string(),
                        attempt,
                        max_attempts,
                        backoff_ms: delay,
                        timestamp: now_ms(),
                    });
                }

                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;

                {
                    executed_attempts = attempt;
                    bus.set_access_policy(label.clone(), bus_policy.clone());
                    let retry_result = trans
                        .run(retry_state, res, bus)
                        .instrument(tracing::info_span!(
                            "NodeRetry",
                            ranvier.node = %label,
                            attempt = attempt
                        ))
                        .await;
                    bus.clear_access_policy();

                    match &retry_result {
                        Outcome::Fault(_) => {
                            final_result = retry_result;
                        }
                        _ => {
                            final_result = retry_result;
                            break;
                        }
                    }
                }
            }
            final_result
        } else {
            result
        }
    } else {
        result
    };

    node_span.record("ranvier.outcome_kind", outcome_kind_name(&result));
    if let Some(target) = outcome_target(&result) {
        node_span.record("ranvier.outcome_target", tracing::field::display(&target));
    }

    // Inject TransitionErrorContext on fault
    if let Outcome::Fault(ref err) = result {
        let pipeline_name = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let ctx = ranvier_core::error::TransitionErrorContext {
            pipeline_name: pipeline_name.clone(),
            transition_name: label.clone(),
            step_index: step_idx as usize,
        };
        // Its own target: an application whose faults are ordinary answers
        // (a refused request) can turn this event off alone.
        tracing::error!(
            target: "ranvier_runtime::fault",
            pipeline = %pipeline_name,
            transition = %label,
            step = step_idx,
            error = ?err,
            "Transition fault"
        );
        bus.insert(ctx);
    }

    let duration_ms = started.elapsed().as_millis() as u64;
    let exit_ts = now_ms();

    if let Some(timeline) = bus.read_mut::<Timeline>() {
        timeline.push(TimelineEvent::NodeExit {
            node_id: node_id.to_string(),
            outcome_type: outcome_type_name(&result),
            duration_ms,
            timestamp: exit_ts,
        });

        if let Outcome::Branch(branch_id, _) = &result {
            timeline.push(TimelineEvent::Branchtaken {
                branch_id: branch_id.clone(),
                timestamp: exit_ts,
            });
        }
    }

    // Push to Saga Stack if Next outcome and snapshot taken
    if let (Outcome::Next(_), Some(snapshot)) = (&result, saga_snapshot)
        && let Some(stack) = bus.read_mut::<SagaStack>()
    {
        stack.push(node_id.to_string(), label.clone(), snapshot);
    }

    if let Some(handle) = bus.read::<PersistenceHandle>() {
        let trace_id = persistence_trace_id(bus);
        let circuit = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let version = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|s| s.effective_version().to_owned())
            .unwrap_or_default();

        // An unknown effect has no result to record: the guard stays armed and
        // reports it like an interrupted one.
        if !result.is_effect_unknown() {
            effect_guard.disarm();
            // Nothing runs between the last step and the terminal event, so
            // the result is stored in the same write.
            let last = matches!(result, Outcome::Next(_))
                && bus
                    .read::<ranvier_core::schematic::Schematic>()
                    .is_some_and(|s| s.nodes.len() as u64 == step_idx + 1);
            persist_encoded_execution_event_as(
                handle,
                &trace_id,
                &circuit,
                &version,
                step_idx,
                Some(node_id.to_string()),
                outcome_kind_name(&result),
                serde_json::to_value(&result).map(Some),
                bus,
                if last {
                    JournalWrite::WithNext
                } else {
                    JournalWrite::Now
                },
            )
            .await;
        }
        drop(effect_guard);
    }

    // An unconfirmed result cannot authorize follow-up work such as DLQ
    // persistence or compensation. Reconciliation owns the next action.
    if bus
        .read::<crate::execution_observation::ActiveObservation>()
        .is_some_and(|active| active.0.has_failure())
    {
        return result;
    }

    // DLQ reporting — only fires after all retries are exhausted (RetryThenDlq)
    // or immediately (SendToDlq). Drop policy skips entirely.
    if let Outcome::Fault(f) = &result
        && !matches!(
            retry_owner,
            NodeRetryOwner::Explicit {
                final_attempt: false,
                ..
            }
        )
    {
        // Read policy and sink, then drop the borrows before mutable timeline access
        let dlq_action = {
            let policy = bus.read::<DlqPolicy>();
            let sink = bus.read::<Arc<dyn DlqSink>>();
            match (sink, policy) {
                (Some(s), Some(p)) if !matches!(p, DlqPolicy::Drop) => Some(s.clone()),
                _ => None,
            }
        };

        if let Some(sink) = dlq_action {
            let exhausted_attempts = match retry_owner {
                NodeRetryOwner::Runtime => dlq_retry_config.map(|_| executed_attempts),
                NodeRetryOwner::Explicit { invocations, .. } => matches!(
                    bus.read::<DlqPolicy>(),
                    Some(DlqPolicy::RetryThenDlq { .. })
                )
                .then(|| u32::try_from(invocations).unwrap_or(u32::MAX)),
            };
            if let Some(total_attempts) = exhausted_attempts
                && let Some(timeline) = bus.read_mut::<Timeline>()
            {
                timeline.push(TimelineEvent::DlqExhausted {
                    node_id: node_id.to_string(),
                    total_attempts,
                    timestamp: now_ms(),
                });
            }

            let trace_id = persistence_trace_id(bus);
            let circuit = bus
                .read::<ranvier_core::schematic::Schematic>()
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let _ = sink
                .store_dead_letter(
                    &trace_id,
                    &circuit,
                    node_id,
                    &format!("{:?}", f),
                    &serde_json::to_vec(&f).unwrap_or_default(),
                )
                .await;
        }
    }

    result
}

#[allow(clippy::too_many_arguments)]
async fn run_this_compensated_step<Out, Next, E, Res, Comp>(
    trans: &(impl Transition<Out, Next, Resources = Res, Error = E> + Clone + 'static),
    comp: &Comp,
    state: Out,
    res: &Res,
    bus: &mut Bus,
    node_id: &str,
    comp_node_id: &str,
    node_label: &str,
    bus_policy: &Option<ranvier_core::bus::BusAccessPolicy>,
    step_idx: u64,
) -> Outcome<Next, E>
where
    Out: serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
    Next: serde::Serialize + serde::de::DeserializeOwned + Send + Sync + 'static,
    E: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + Send + Sync + 'static,
    Res: Send + Sync + 'static,
    Comp: Transition<Out, (), Resources = Res, Error = E> + Clone + Send + Sync + 'static,
{
    if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() {
        if active.0.is_blocked() {
            return Outcome::emit("execution.persistence.effect_blocked", None);
        }
        if active.0.has_unconfirmed_result_write() {
            return Outcome::emit("execution.persistence.result_unconfirmed", None);
        }
    }
    let label = trans.label();

    let enter_ts = now_ms();
    if let Some(timeline) = bus.read_mut::<Timeline>() {
        timeline.push(TimelineEvent::NodeEnter {
            node_id: node_id.to_string(),
            node_label: node_label.to_string(),
            timestamp: enter_ts,
        });
    }

    // Reserve a recoverable input before this compensated transition can run.
    // A serialization error cannot be replaced with an empty rollback payload.
    let recovery_input =
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| serde_json::to_vec(&state)))
        {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(_)) | Err(_) => {
                if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active.0.block(crate::PersistenceOperation::RecoveryPayload);
                }
                return Outcome::emit("execution.compensation.input_encoding_failed", None);
            }
        };
    let saga_snapshot = matches!(bus.read::<SagaPolicy>(), Some(SagaPolicy::Enabled))
        .then(|| recovery_input.clone());

    if !persist_effect_intent(&state, bus, node_id, step_idx).await {
        return Outcome::emit("execution.persistence.intent_unconfirmed", None);
    }
    let mut effect_guard = EffectResultGuard::arm(bus);
    if let Some(observation) = bus.read::<crate::execution_observation::ActiveObservation>() {
        observation.0.effect_at(&label);
    }
    let node_span = tracing::info_span!(
        "Node",
        ranvier.node = %label,
        ranvier.step = step_idx,
        ranvier.compensation = false,
        ranvier.outcome_kind = tracing::field::Empty
    );
    let started = std::time::Instant::now();
    bus.set_access_policy(label.clone(), bus_policy.clone());
    let result = trans
        .run(state.clone(), res, bus)
        .instrument(node_span.clone())
        .await;
    bus.clear_access_policy();
    node_span.record("ranvier.outcome_kind", outcome_kind_name(&result));

    let duration_ms = started.elapsed().as_millis() as u64;
    let exit_ts = now_ms();

    if let Some(timeline) = bus.read_mut::<Timeline>() {
        timeline.push(TimelineEvent::NodeExit {
            node_id: node_id.to_string(),
            outcome_type: outcome_type_name(&result),
            duration_ms,
            timestamp: exit_ts,
        });
    }

    // Register undo state before an awaited result write can be cancelled.
    if let (Outcome::Next(_), Some(snapshot)) = (&result, saga_snapshot)
        && let Some(stack) = bus.read_mut::<SagaStack>()
    {
        stack.push(node_id.to_string(), label.clone(), snapshot);
    }

    // Record every transition result independently of Saga snapshot policy.
    if let Some(handle) = bus.read::<PersistenceHandle>() {
        let trace_id = persistence_trace_id(bus);
        let circuit = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let version = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|s| s.effective_version().to_owned())
            .unwrap_or_default();

        // An unknown effect has no result to record: the guard stays armed and
        // reports it like an interrupted one.
        if !result.is_effect_unknown() {
            effect_guard.disarm();
            persist_encoded_execution_event(
                handle,
                &trace_id,
                &circuit,
                &version,
                step_idx,
                Some(node_id.to_string()),
                outcome_kind_name(&result),
                serde_json::to_value(&result).map(Some),
                bus,
            )
            .await;
        }
        drop(effect_guard);
    }

    // The transition result must be durable before its compensation hook can
    // run. An unknown result write is reconciled, never automatically undone.
    if bus
        .read::<crate::execution_observation::ActiveObservation>()
        .is_some_and(|active| active.0.has_failure())
    {
        return result;
    }

    // Automated Compensation Trigger
    if let Outcome::Fault(ref err) = result {
        if compensation_auto_trigger(bus) {
            tracing::info!(
                ranvier.node = %label,
                ranvier.compensation.trigger = "saga",
                error = ?err,
                "Saga compensation triggered"
            );

            if let Some(timeline) = bus.read_mut::<Timeline>() {
                timeline.push(TimelineEvent::NodeEnter {
                    node_id: comp_node_id.to_string(),
                    node_label: format!("Compensate: {}", comp.label()),
                    timestamp: exit_ts,
                });
            }

            // Only a completed linear compensation acknowledges successful undo.
            // Other control outcomes must remain visible without replacing the
            // original business fault or claiming that an effect was reversed.
            use crate::saga_report::{SagaRollbackJournal, SagaRollbackOutcome};
            let trace_id = persistence_trace_id(bus);
            let journal = bus
                .read::<SagaRollbackJournal>()
                .filter(|journal| journal.matches_trace(&trace_id))
                .cloned()
                .unwrap_or_else(|| SagaRollbackJournal::new(&trace_id));
            journal.push_task(ranvier_core::saga::SagaTask {
                node_id: comp_node_id.to_string(),
                node_label: comp.label(),
                input_snapshot: recovery_input.clone(),
            });
            bus.insert(journal.clone());
            if !persist_effect_intent(&state, bus, comp_node_id, step_idx.saturating_add(1)).await {
                return result;
            }
            use futures_util::FutureExt as _;
            let active = bus
                .read::<crate::execution_observation::ActiveObservation>()
                .cloned();
            let deadline = active.as_ref().and_then(|active| active.0.begin_cleanup());
            if deadline.is_some() {
                bus.set_cancellation_token(ranvier_core::CancellationToken::new());
            }
            let not_invoked =
                deadline.is_some_and(|deadline| deadline <= tokio::time::Instant::now());
            let compensation_result = {
                let cleanup =
                    std::panic::AssertUnwindSafe(async { comp.run(state, res, bus).await })
                        .catch_unwind();
                match deadline {
                    Some(_) if not_invoked => None,
                    Some(deadline) => tokio::time::timeout_at(deadline, cleanup).await.ok(),
                    None => Some(cleanup.await),
                }
            };
            bus.clear_access_policy();
            let observation = match &compensation_result {
                Some(Ok(Outcome::Next(()))) => SagaRollbackOutcome::Completed,
                Some(Ok(Outcome::Fault(_))) => SagaRollbackOutcome::Fault,
                Some(Ok(Outcome::Emit(_, _))) => SagaRollbackOutcome::Emitted,
                Some(Ok(Outcome::Branch(_, _))) => SagaRollbackOutcome::Branched,
                Some(Ok(Outcome::Jump(_, _))) => SagaRollbackOutcome::Jumped,
                Some(Err(_)) => SagaRollbackOutcome::Panicked,
                None if not_invoked => SagaRollbackOutcome::NotInvoked,
                None => SagaRollbackOutcome::InProgress,
            };
            journal.settle(observation);
            #[cfg(feature = "streaming")]
            if compensation_result.is_none() {
                if let Some(active) = &active {
                    active.0.cleanup_expired();
                }
            }
            if compensation_result.is_some()
                && !matches!(bus.read::<SagaPolicy>(), Some(SagaPolicy::Enabled))
            {
                journal.finish();
            }
            bus.insert(journal);

            let compensation_kind = if matches!(compensation_result, Some(Ok(Outcome::Next(())))) {
                "Compensated"
            } else {
                "CompensationIncomplete"
            };

            if let Some(timeline) = bus.read_mut::<Timeline>() {
                timeline.push(TimelineEvent::NodeExit {
                    node_id: comp_node_id.to_string(),
                    outcome_type: if compensation_kind == "Compensated" {
                        compensation_kind.to_string()
                    } else {
                        match &compensation_result {
                            Some(Ok(outcome)) => outcome_type_name(outcome),
                            Some(Err(_)) => "Panicked".to_string(),
                            None if not_invoked => "NotInvoked".to_string(),
                            None => "Interrupted".to_string(),
                        }
                    },
                    duration_ms: 0,
                    timestamp: now_ms(),
                });
            }

            if let Some(handle) = bus.read::<PersistenceHandle>() {
                let trace_id = persistence_trace_id(bus);
                let circuit = bus
                    .read::<ranvier_core::schematic::Schematic>()
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                let version = bus
                    .read::<ranvier_core::schematic::Schematic>()
                    .map(|s| s.effective_version().to_owned())
                    .unwrap_or_default();

                let confirmation = persist_encoded_execution_event(
                    handle,
                    &trace_id,
                    &circuit,
                    &version,
                    step_idx + 1, // Compensation node index
                    Some(comp_node_id.to_string()),
                    compensation_kind,
                    if compensation_kind == "Compensated" {
                        Ok(None)
                    } else {
                        match &compensation_result {
                            Some(Ok(outcome)) => serde_json::to_value(outcome).map(Some),
                            Some(Err(_)) => Ok(Some(serde_json::json!({"status": "panicked"}))),
                            None => Ok(Some(serde_json::json!({"status": if not_invoked { "not_invoked" } else { "interrupted" }}))),
                        }
                    },
                    bus,
                )
                .await;
                if confirmation == crate::execution_report::StoreConfirmation::Unconfirmed
                    && let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active
                        .0
                        .block(crate::execution_report::PersistenceOperation::CompensationEvent);
                }
            }
        }
    }

    // DLQ reporting for compensated steps
    if let Outcome::Fault(f) = &result
        && let (Some(sink), Some(policy)) =
            (bus.read::<Arc<dyn DlqSink>>(), bus.read::<DlqPolicy>())
    {
        let should_dlq = !matches!(policy, DlqPolicy::Drop);
        if should_dlq {
            let trace_id = persistence_trace_id(bus);
            let circuit = bus
                .read::<ranvier_core::schematic::Schematic>()
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let _ = sink
                .store_dead_letter(
                    &trace_id,
                    &circuit,
                    node_id,
                    &format!("{:?}", f),
                    &serde_json::to_vec(&f).unwrap_or_default(),
                )
                .await;
        }
    }

    result
}

/// When an event of the execution journal is written.
enum JournalWrite {
    Now,
    /// Together with the next write, if the store can do that; otherwise now.
    /// Only for events that nothing depends on before that next write.
    WithNext,
    /// Now, with the completion of the trace. Only when
    /// [`PersistenceHandle::writes_batches`].
    Completing(CompletionState),
}

/// Write the events that still wait for a next write, when the execution
/// stops without one. Failures are observed by the execution report.
async fn flush_execution_events(handle: Option<&PersistenceHandle>) {
    if let Some(handle) = handle
        && handle.write(None, None).await.is_err()
    {
        tracing::warn!(
            store_operation = "append",
            "Failed to append persistence envelope"
        );
    }
}

#[allow(clippy::too_many_arguments)]
async fn persist_encoded_execution_event(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Result<Option<serde_json::Value>, serde_json::Error>,
    bus: &Bus,
) -> crate::execution_report::StoreConfirmation {
    persist_encoded_execution_event_as(
        handle,
        trace_id,
        circuit,
        schematic_version,
        step,
        node_id,
        outcome_kind,
        payload,
        bus,
        JournalWrite::Now,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn persist_encoded_execution_event_as(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Result<Option<serde_json::Value>, serde_json::Error>,
    bus: &Bus,
    write: JournalWrite,
) -> crate::execution_report::StoreConfirmation {
    let event_type =
        crate::persistence::persistence_event_type_for(outcome_kind, node_id.as_deref());
    persist_encoded_execution_event_with_type(
        handle,
        trace_id,
        circuit,
        schematic_version,
        step,
        node_id,
        outcome_kind,
        payload,
        bus,
        event_type,
        write,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn persist_encoded_execution_checkpoint_event(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: String,
    outcome_kind: &str,
    payload: Result<Option<serde_json::Value>, serde_json::Error>,
    bus: &Bus,
) -> crate::execution_report::StoreConfirmation {
    persist_encoded_execution_event_with_type(
        handle,
        trace_id,
        circuit,
        schematic_version,
        step,
        Some(node_id),
        outcome_kind,
        payload,
        bus,
        crate::PersistenceEventType::Checkpoint,
        JournalWrite::Now,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn persist_encoded_execution_event_with_type(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Result<Option<serde_json::Value>, serde_json::Error>,
    bus: &Bus,
    event_type: crate::PersistenceEventType,
    write: JournalWrite,
) -> crate::execution_report::StoreConfirmation {
    let payload = match payload {
        Ok(payload) => payload,
        Err(_) => {
            if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() {
                let operation = match event_type {
                    crate::PersistenceEventType::Enter | crate::PersistenceEventType::Intent => {
                        crate::execution_report::PersistenceOperation::Intent
                    }
                    crate::PersistenceEventType::Result => {
                        crate::execution_report::PersistenceOperation::Result
                    }
                    crate::PersistenceEventType::Checkpoint => {
                        crate::execution_report::PersistenceOperation::Result
                    }
                    crate::PersistenceEventType::Terminal => {
                        crate::execution_report::PersistenceOperation::Terminal
                    }
                    crate::PersistenceEventType::Compensation => {
                        crate::execution_report::PersistenceOperation::CompensationEvent
                    }
                };
                active.0.encoding_failed(operation);
                if matches!(
                    operation,
                    crate::execution_report::PersistenceOperation::Intent
                ) {
                    active.0.block(operation);
                }
            }
            // No append was attempted. Do not fabricate a null recovery value
            // or expose the serializer's private error text.
            return crate::execution_report::StoreConfirmation::Unconfirmed;
        }
    };
    persist_execution_event_with_type(
        handle,
        trace_id,
        circuit,
        schematic_version,
        step,
        node_id,
        outcome_kind,
        payload,
        event_type,
        write,
    )
    .await
    .0
}

fn persistence_encoding_failed(bus: &Bus) -> bool {
    bus.read::<crate::execution_observation::ActiveObservation>()
        .is_some_and(|active| active.0.has_encoding_failure())
}

#[allow(clippy::too_many_arguments)]
pub async fn persist_execution_event(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
) -> crate::execution_report::StoreConfirmation {
    let event_type =
        crate::persistence::persistence_event_type_for(outcome_kind, node_id.as_deref());
    persist_execution_event_with_type(
        handle,
        trace_id,
        circuit,
        schematic_version,
        step,
        node_id,
        outcome_kind,
        payload,
        event_type,
        JournalWrite::Now,
    )
    .await
    .0
}

#[allow(clippy::too_many_arguments)]
async fn persist_execution_event_with_type(
    handle: &PersistenceHandle,
    trace_id: &str,
    circuit: &str,
    schematic_version: &str,
    step: u64,
    node_id: Option<String>,
    outcome_kind: &str,
    payload: Option<serde_json::Value>,
    event_type: crate::PersistenceEventType,
    write: JournalWrite,
) -> (crate::execution_report::StoreConfirmation, u64) {
    let event_sequence = handle.allocate_event_sequence();
    let envelope = PersistenceEnvelope {
        trace_id: trace_id.to_string(),
        circuit: circuit.to_string(),
        schematic_version: schematic_version.to_string(),
        event_sequence,
        event_type,
        step,
        node_id,
        outcome_kind: outcome_kind.to_string(),
        timestamp_ms: now_ms(),
        payload_hash: None,
        payload,
    };

    let completion = match write {
        JournalWrite::WithNext if handle.writes_batches() => {
            handle.hold(envelope);
            return (
                crate::execution_report::StoreConfirmation::Confirmed,
                event_sequence,
            );
        }
        JournalWrite::Now | JournalWrite::WithNext => None,
        JournalWrite::Completing(completion) => Some(completion),
    };
    if handle.write(Some(envelope), completion).await.is_err() {
        tracing::warn!(
            trace_id = %trace_id,
            circuit = %circuit,
            step,
            outcome_kind = %outcome_kind,
            store_operation = "append",
            "Failed to append persistence envelope"
        );
        (
            crate::execution_report::StoreConfirmation::Unconfirmed,
            event_sequence,
        )
    } else {
        (
            crate::execution_report::StoreConfirmation::Confirmed,
            event_sequence,
        )
    }
}

pub(crate) async fn persist_completion(
    handle: &PersistenceHandle,
    trace_id: &str,
    completion: CompletionState,
) -> crate::execution_report::StoreConfirmation {
    let store = handle.store();
    if store.complete(trace_id, completion).await.is_err() {
        tracing::warn!(
            trace_id = %trace_id,
            store_operation = "complete",
            "Failed to complete persistence trace"
        );
        crate::execution_report::StoreConfirmation::Unconfirmed
    } else {
        crate::execution_report::StoreConfirmation::Confirmed
    }
}

fn external_compensation_journal(bus: &mut Bus, trace_id: &str) -> crate::SagaRollbackJournal {
    let journal = bus
        .read::<crate::SagaRollbackJournal>()
        .filter(|journal| journal.matches_trace(trace_id))
        .cloned()
        .unwrap_or_else(|| crate::SagaRollbackJournal::new(trace_id));
    bus.insert(journal.clone());
    journal
}

async fn run_compensation(
    handle: &CompensationHandle,
    context: CompensationContext,
    retry_policy: CompensationRetryPolicy,
    idempotency: Option<CompensationIdempotencyHandle>,
    observation: Option<Arc<crate::execution_observation::Observation>>,
    journal: Option<crate::SagaRollbackJournal>,
) -> bool {
    use crate::saga_report::{ExternalCompensationRecovery, SagaRollbackOutcome};
    use futures_util::FutureExt as _;
    let recovery = ExternalCompensationRecovery {
        #[cfg(feature = "streaming")]
        context: context.clone(),
        #[cfg(feature = "streaming")]
        idempotency: idempotency.clone(),
        invoked: Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let prior_finished = journal
        .as_ref()
        .is_none_or(crate::SagaRollbackJournal::can_finish_external);
    let index = journal
        .as_ref()
        .map(|journal| journal.push_external(recovery.clone()));
    let deadline = observation
        .as_ref()
        .and_then(|active| active.begin_cleanup());
    let result = {
        let cleanup = std::panic::AssertUnwindSafe(async {
            run_compensation_unbounded(
                handle,
                context,
                retry_policy,
                idempotency,
                observation.clone(),
                &recovery,
            )
            .await
        })
        .catch_unwind();
        match deadline {
            Some(deadline) if deadline <= tokio::time::Instant::now() => None,
            Some(deadline) => tokio::time::timeout_at(deadline, cleanup).await.ok(),
            None => Some(cleanup.await),
        }
    };
    let outcome = match result {
        Some(Ok(true)) => SagaRollbackOutcome::Completed,
        Some(Ok(false)) if !recovery.invoked.load(std::sync::atomic::Ordering::SeqCst) => {
            SagaRollbackOutcome::NotInvoked
        }
        Some(Ok(false)) => SagaRollbackOutcome::Fault,
        Some(Err(_)) => SagaRollbackOutcome::Panicked,
        None if recovery.invoked.load(std::sync::atomic::Ordering::SeqCst) => {
            SagaRollbackOutcome::InProgress
        }
        None => SagaRollbackOutcome::NotInvoked,
    };
    if result.is_none() {
        if let Some(active) = &observation {
            active.cleanup_expired();
        }
    }
    if let (Some(journal), Some(index)) = (journal, index) {
        journal.settle_external(index, outcome);
        if result.is_some() && prior_finished {
            journal.finish();
        }
    }
    matches!(result, Some(Ok(true)))
}

async fn run_compensation_unbounded(
    handle: &CompensationHandle,
    context: CompensationContext,
    retry_policy: CompensationRetryPolicy,
    idempotency: Option<CompensationIdempotencyHandle>,
    observation: Option<Arc<crate::execution_observation::Observation>>,
    recovery: &crate::saga_report::ExternalCompensationRecovery,
) -> bool {
    let hook = handle.hook();
    let key = crate::persistence::compensation_idempotency_key(&context);

    if let Some(store_handle) = idempotency.as_ref() {
        let store = store_handle.store();
        match store.was_compensated(&key).await {
            Ok(true) => {
                tracing::info!(
                    trace_id = %context.trace_id,
                    circuit = %context.circuit,
                    key = %key,
                    "Compensation already recorded; skipping duplicate hook execution"
                );
                return true;
            }
            Ok(false) => {}
            Err(_) => {
                tracing::warn!(
                    trace_id = %context.trace_id,
                    key = %key,
                    store_operation = "compensation_idempotency_read",
                    "Failed to check compensation idempotency state"
                );
                return false;
            }
        }
    }

    let max_attempts = retry_policy.max_attempts.max(1);
    for attempt in 1..=max_attempts {
        if let Some(observation) = &observation {
            observation.effect();
        }
        recovery
            .invoked
            .store(true, std::sync::atomic::Ordering::SeqCst);
        match hook.compensate(context.clone()).await {
            Ok(()) => {
                if let Some(store_handle) = idempotency.as_ref() {
                    let store = store_handle.store();
                    if store.mark_compensated(&key).await.is_err() {
                        tracing::warn!(
                            trace_id = %context.trace_id,
                            key = %key,
                            store_operation = "compensation_idempotency_write",
                            "Failed to mark compensation idempotency state"
                        );
                        return false;
                    }
                }
                return true;
            }
            Err(_) => {
                let is_last = attempt == max_attempts;
                tracing::warn!(
                    trace_id = %context.trace_id,
                    circuit = %context.circuit,
                    fault_kind = %context.fault_kind,
                    fault_step = context.fault_step,
                    attempt,
                    max_attempts,
                    failure_source = "compensation_hook",
                    "Compensation hook attempt failed"
                );
                if !is_last && retry_policy.backoff_ms > 0 {
                    tokio::time::sleep(tokio::time::Duration::from_millis(retry_policy.backoff_ms))
                        .await;
                }
            }
        }
    }
    false
}

fn ensure_timeline(bus: &mut Bus) -> bool {
    if bus.has::<Timeline>() {
        false
    } else {
        bus.insert(Timeline::new());
        true
    }
}

fn should_attach_timeline(bus: &Bus) -> bool {
    // Respect explicitly provided timeline collector from caller.
    if bus.has::<Timeline>() {
        return true;
    }

    // Attach timeline when runtime export path exists.
    has_timeline_output_path()
}

fn has_timeline_output_path() -> bool {
    std::env::var("RANVIER_TIMELINE_OUTPUT")
        .ok()
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

fn timeline_sample_rate() -> f64 {
    std::env::var("RANVIER_TIMELINE_SAMPLE_RATE")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map(|v| v.clamp(0.0, 1.0))
        .unwrap_or(1.0)
}

fn sampled_by_bus_id(bus_id: uuid::Uuid, rate: f64) -> bool {
    if rate <= 0.0 {
        return false;
    }
    if rate >= 1.0 {
        return true;
    }
    let bucket = (bus_id.as_u128() % 10_000) as f64 / 10_000.0;
    bucket < rate
}

fn timeline_adaptive_policy() -> String {
    std::env::var("RANVIER_TIMELINE_ADAPTIVE")
        .unwrap_or_else(|_| "fault_branch".to_string())
        .to_ascii_lowercase()
}

fn should_force_export<Out, E>(outcome: &Outcome<Out, E>, policy: &str) -> bool {
    match policy {
        "off" => false,
        "fault_only" => matches!(outcome, Outcome::Fault(_)),
        "fault_branch_emit" => {
            matches!(
                outcome,
                Outcome::Fault(_) | Outcome::Branch(_, _) | Outcome::Emit(_, _)
            )
        }
        _ => matches!(outcome, Outcome::Fault(_) | Outcome::Branch(_, _)),
    }
}

#[derive(Default, Clone)]
struct SamplingStats {
    total_decisions: u64,
    exported: u64,
    skipped: u64,
    sampled_exports: u64,
    forced_exports: u64,
    last_mode: String,
    last_policy: String,
    last_updated_ms: u64,
}

static TIMELINE_SAMPLING_STATS: OnceLock<Mutex<SamplingStats>> = OnceLock::new();

fn stats_cell() -> &'static Mutex<SamplingStats> {
    TIMELINE_SAMPLING_STATS.get_or_init(|| Mutex::new(SamplingStats::default()))
}

fn record_sampling_stats(exported: bool, sampled: bool, forced: bool, mode: &str, policy: &str) {
    let snapshot = {
        let mut stats = match stats_cell().lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };

        stats.total_decisions += 1;
        if exported {
            stats.exported += 1;
        } else {
            stats.skipped += 1;
        }
        if sampled && exported {
            stats.sampled_exports += 1;
        }
        if forced && exported {
            stats.forced_exports += 1;
        }
        stats.last_mode = mode.to_string();
        stats.last_policy = policy.to_string();
        stats.last_updated_ms = now_ms();
        stats.clone()
    };

    tracing::debug!(
        ranvier.timeline.total_decisions = snapshot.total_decisions,
        ranvier.timeline.exported = snapshot.exported,
        ranvier.timeline.skipped = snapshot.skipped,
        ranvier.timeline.sampled_exports = snapshot.sampled_exports,
        ranvier.timeline.forced_exports = snapshot.forced_exports,
        ranvier.timeline.mode = %snapshot.last_mode,
        ranvier.timeline.policy = %snapshot.last_policy,
        "Timeline sampling stats updated"
    );

    if let Some(path) = timeline_stats_output_path() {
        let payload = serde_json::json!({
            "total_decisions": snapshot.total_decisions,
            "exported": snapshot.exported,
            "skipped": snapshot.skipped,
            "sampled_exports": snapshot.sampled_exports,
            "forced_exports": snapshot.forced_exports,
            "last_mode": snapshot.last_mode,
            "last_policy": snapshot.last_policy,
            "last_updated_ms": snapshot.last_updated_ms
        });
        if let Some(parent) = Path::new(&path).parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(err) = fs::write(&path, payload.to_string()) {
            tracing::warn!("Failed to write timeline sampling stats {}: {}", path, err);
        }
    }
}

fn timeline_stats_output_path() -> Option<String> {
    std::env::var("RANVIER_TIMELINE_STATS_OUTPUT")
        .ok()
        .filter(|v| !v.trim().is_empty())
}

fn write_timeline_with_policy(
    path: &str,
    mode: &str,
    mut timeline: Timeline,
) -> Result<(), String> {
    match mode {
        "append" => {
            if Path::new(path).exists() {
                let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
                match serde_json::from_str::<Timeline>(&content) {
                    Ok(mut existing) => {
                        existing.events.append(&mut timeline.events);
                        existing.sort();
                        if let Some(max_events) = max_events_limit() {
                            truncate_timeline_events(&mut existing, max_events);
                        }
                        write_timeline_json(path, &existing)
                    }
                    Err(_) => {
                        // Fallback: if existing is invalid, replace with current timeline
                        if let Some(max_events) = max_events_limit() {
                            truncate_timeline_events(&mut timeline, max_events);
                        }
                        write_timeline_json(path, &timeline)
                    }
                }
            } else {
                if let Some(max_events) = max_events_limit() {
                    truncate_timeline_events(&mut timeline, max_events);
                }
                write_timeline_json(path, &timeline)
            }
        }
        "rotate" => {
            let rotated_path = rotated_path(path, now_ms());
            write_timeline_json(rotated_path.to_string_lossy().as_ref(), &timeline)?;
            if let Some(keep) = rotate_keep_limit() {
                cleanup_rotated_files(path, keep)?;
            }
            Ok(())
        }
        _ => write_timeline_json(path, &timeline),
    }
}

fn write_timeline_json(path: &str, timeline: &Timeline) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(timeline).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

fn rotated_path(path: &str, suffix: u64) -> PathBuf {
    let p = Path::new(path);
    let parent = p.parent().unwrap_or_else(|| Path::new(""));
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("timeline");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("json");
    parent.join(format!("{}_{}.{}", stem, suffix, ext))
}

fn max_events_limit() -> Option<usize> {
    std::env::var("RANVIER_TIMELINE_MAX_EVENTS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
}

fn rotate_keep_limit() -> Option<usize> {
    std::env::var("RANVIER_TIMELINE_ROTATE_KEEP")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|v| *v > 0)
}

fn truncate_timeline_events(timeline: &mut Timeline, max_events: usize) {
    let len = timeline.events.len();
    if len > max_events {
        let keep_from = len - max_events;
        timeline.events = timeline.events.split_off(keep_from);
    }
}

fn cleanup_rotated_files(base_path: &str, keep: usize) -> Result<(), String> {
    let p = Path::new(base_path);
    let parent = p.parent().unwrap_or_else(|| Path::new("."));
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("timeline");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("json");
    let prefix = format!("{}_", stem);
    let suffix = format!(".{}", ext);

    let mut files = fs::read_dir(parent)
        .map_err(|e| e.to_string())?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&prefix) && name.ends_with(&suffix)
        })
        .map(|entry| {
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (entry.path(), modified)
        })
        .collect::<Vec<_>>();

    files.sort_by_key(|file| std::cmp::Reverse(file.1));
    for (path, _) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

fn bus_capability_schema_from_policy(
    policy: Option<ranvier_core::bus::BusAccessPolicy>,
) -> Option<BusCapabilitySchema> {
    let policy = policy?;

    let mut allow = policy
        .allow
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.type_name.to_string())
        .collect::<Vec<_>>();
    let mut deny = policy
        .deny
        .into_iter()
        .map(|entry| entry.type_name.to_string())
        .collect::<Vec<_>>();
    allow.sort();
    deny.sort();

    if allow.is_empty() && deny.is_empty() {
        return None;
    }

    Some(BusCapabilitySchema { allow, deny })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn persistence_load_accepts_wrapped_nullable_next_without_mutation() {
        for payload in [
            serde_json::json!({"Next": null}),
            serde_json::json!({"Next": 7}),
        ] {
            let store = InMemoryPersistenceStore::new();
            let handle = PersistenceHandle::from_store(store.clone());
            for (step, node_id, outcome_kind, value) in [
                (0, None, "Enter", None),
                (
                    1,
                    Some("node".to_string()),
                    "Intent",
                    Some(serde_json::json!({"input": 7})),
                ),
            ] {
                assert_eq!(
                    persist_execution_event(
                        &handle,
                        "nullable",
                        "fixture",
                        "1",
                        step,
                        node_id,
                        outcome_kind,
                        value,
                    )
                    .await,
                    crate::execution_report::StoreConfirmation::Confirmed
                );
            }
            assert_eq!(
                persist_execution_event(
                    &handle,
                    "nullable",
                    "fixture",
                    "1",
                    1,
                    Some("node".into()),
                    "Next",
                    Some(payload.clone())
                )
                .await,
                crate::execution_report::StoreConfirmation::Confirmed
            );
            let before = serde_json::to_value(store.load("nullable").await.unwrap()).unwrap();
            let (step, _, _, node, restored, completion, _) =
                load_persistence_version(&handle, "nullable").await.unwrap();
            assert_eq!(step, 2);
            assert_eq!(node.as_deref(), Some("node"));
            assert_eq!(restored, Some(payload["Next"].clone()));
            assert_eq!(completion, None);
            assert_eq!(
                serde_json::to_value(store.load("nullable").await.unwrap()).unwrap(),
                before
            );
        }
    }

    use super::{
        Axon, ParallelBusPolicy, ParallelStrategy, inspector_dev_mode_from_value,
        inspector_enabled_from_value, load_persistence_version, persist_completion,
        persist_execution_event, run_compensation, sampled_by_bus_id, should_force_export,
    };
    use crate::persistence::{
        CompensationContext, CompensationHandle, CompensationHook, CompensationIdempotencyHandle,
        CompensationIdempotencyStore, CompensationRetryPolicy, CompletionState,
        InMemoryCompensationIdempotencyStore, InMemoryPersistenceStore, Intervention,
        PersistedTrace, PersistenceAutoComplete, PersistenceEnvelope, PersistenceHandle,
        PersistenceStore, PersistenceTraceId, ResumeCursor,
    };
    use anyhow::Result;
    use async_trait::async_trait;
    use ranvier_core::event::{DlqPolicy, DlqSink};
    use ranvier_core::saga::SagaStack;
    #[cfg(feature = "inspector")]
    use ranvier_core::telemetry::{AuditLogger, InterventionEvent};
    use ranvier_core::timeline::{Timeline, TimelineEvent};
    use ranvier_core::{Bus, BusAccessError, BusAccessPolicy, BusTypeRef, Outcome, Transition};
    use serde::{Deserialize, Serialize};
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex as StdMutex};
    use tokio::sync::Mutex;
    use uuid::Uuid;

    const PERSISTENCE_ERROR_SENTINEL: &str = "db_password=ranvier-test-secret";

    struct LostAcknowledgementStore(InMemoryPersistenceStore);

    #[async_trait]
    impl PersistenceStore for LostAcknowledgementStore {
        async fn append(&self, event: PersistenceEnvelope) -> Result<()> {
            self.0.append(event).await?;
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }
        async fn complete(&self, trace: &str, completion: CompletionState) -> Result<()> {
            self.0.complete(trace, completion).await?;
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }
        async fn load(&self, trace: &str) -> Result<Option<PersistedTrace>> {
            self.0.load(trace).await
        }
        async fn resume(&self, trace: &str, step: u64) -> Result<ResumeCursor> {
            self.0.resume(trace, step).await
        }
        async fn save_intervention(&self, trace: &str, value: Intervention) -> Result<()> {
            self.0.save_intervention(trace, value).await
        }
    }

    #[tokio::test]
    async fn persistence_helpers_do_not_infer_noncommit_from_lost_acknowledgement() {
        use crate::execution_report::StoreConfirmation;
        let store = InMemoryPersistenceStore::new();
        let handle = PersistenceHandle::from_store(LostAcknowledgementStore(store.clone()));
        assert_eq!(
            persist_execution_event(&handle, "lost-ack", "fixture", "1", 0, None, "Enter", None)
                .await,
            StoreConfirmation::Unconfirmed
        );
        let appended = store.load("lost-ack").await.unwrap().unwrap();
        assert_eq!(appended.events.len(), 1);
        assert_eq!(appended.completion, None);
        store
            .append(crate::PersistenceEnvelope {
                trace_id: "lost-ack".into(),
                circuit: "fixture".into(),
                schematic_version: "1".into(),
                event_sequence: 1,
                event_type: crate::PersistenceEventType::Terminal,
                step: 1,
                node_id: None,
                outcome_kind: "Next".into(),
                timestamp_ms: 1_700_000_000_001,
                payload_hash: None,
                payload: Some(serde_json::json!({"Next": 1})),
            })
            .await
            .unwrap();
        assert_eq!(
            persist_completion(&handle, "lost-ack", CompletionState::Success).await,
            StoreConfirmation::Unconfirmed
        );
        let completed = store.load("lost-ack").await.unwrap().unwrap();
        assert_eq!(completed.events.len(), 2);
        assert_eq!(completed.events[0], appended.events[0]);
        assert_eq!(
            completed.events[1].event_type,
            crate::PersistenceEventType::Terminal
        );
        assert_eq!(completed.completion, Some(CompletionState::Success));
    }

    #[tokio::test]
    async fn persistence_helpers_confirm_actual_event_and_completion() {
        use crate::execution_report::StoreConfirmation;
        let store = InMemoryPersistenceStore::new();
        let handle = PersistenceHandle::from_store(store.clone());
        assert_eq!(
            persist_execution_event(&handle, "confirmed", "fixture", "1", 0, None, "Enter", None)
                .await,
            StoreConfirmation::Confirmed
        );
        assert_eq!(
            persist_execution_event(
                &handle,
                "confirmed",
                "fixture",
                "1",
                1,
                None,
                "Next",
                Some(serde_json::json!({"Next": 7})),
            )
            .await,
            StoreConfirmation::Confirmed
        );
        let before = store.load("confirmed").await.unwrap().unwrap();
        assert_eq!(before.events.len(), 2);
        assert_eq!(before.completion, None);
        assert_eq!(
            persist_completion(&handle, "confirmed", CompletionState::Success).await,
            StoreConfirmation::Confirmed
        );
        let after = store.load("confirmed").await.unwrap().unwrap();
        assert_eq!(after.events, before.events);
        assert_eq!(after.completion, Some(CompletionState::Success));
        // A later rejected write must not be promoted by earlier acknowledgements.
        assert_eq!(
            persist_execution_event(&handle, "confirmed", "fixture", "1", 1, None, "Next", None)
                .await,
            StoreConfirmation::Unconfirmed
        );
        assert_eq!(store.load("confirmed").await.unwrap().unwrap(), after);
    }

    #[derive(Clone)]
    struct SecretFailingPersistenceStore;

    #[async_trait]
    impl PersistenceStore for SecretFailingPersistenceStore {
        async fn append(&self, _envelope: PersistenceEnvelope) -> Result<()> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }

        async fn load(&self, _trace_id: &str) -> Result<Option<PersistedTrace>> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }

        async fn resume(&self, _trace_id: &str, _resume_from_step: u64) -> Result<ResumeCursor> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }

        async fn complete(&self, _trace_id: &str, _completion: CompletionState) -> Result<()> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }

        async fn save_intervention(
            &self,
            _trace_id: &str,
            _intervention: Intervention,
        ) -> Result<()> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }
    }

    struct SecretFailingCompensationHook;

    #[async_trait]
    impl CompensationHook for SecretFailingCompensationHook {
        async fn compensate(&self, _context: CompensationContext) -> Result<()> {
            Err(anyhow::anyhow!(PERSISTENCE_ERROR_SENTINEL))
        }
    }

    #[derive(Clone)]
    struct CapturedLogWriter(Arc<StdMutex<Vec<u8>>>);

    #[derive(Debug, Clone, serde::Serialize)]
    struct PrivateJumpInput;

    impl<'de> serde::Deserialize<'de> for PrivateJumpInput {
        fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
            Err(serde::de::Error::custom("private-jump-decode-sentinel"))
        }
    }

    #[derive(Clone)]
    struct CountJumpCalls(Arc<std::sync::atomic::AtomicUsize>);

    #[async_trait]
    impl Transition<PrivateJumpInput, PrivateJumpInput> for CountJumpCalls {
        type Error = String;
        type Resources = ();
        async fn run(
            &self,
            input: PrivateJumpInput,
            _: &(),
            _: &mut Bus,
        ) -> Outcome<PrivateJumpInput, String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Outcome::Next(input)
        }
    }

    #[async_trait]
    impl Transition<PrivateJumpInput, ()> for CountJumpCalls {
        type Error = String;
        type Resources = ();
        async fn run(&self, _: PrivateJumpInput, _: &(), _: &mut Bus) -> Outcome<(), String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Outcome::Next(())
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn manual_jump_decode_error_redacts_response_and_logs() {
        let logs = Arc::new(StdMutex::new(Vec::new()));
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || CapturedLogWriter(writer.clone()))
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        for compensated in [false, true] {
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let prefix = Axon::<PrivateJumpInput, PrivateJumpInput, String>::new("jump-redaction")
                .with_saga_policy(ranvier_core::saga::SagaPolicy::Enabled)
                .then::<PrivateJumpInput, _>(CountJumpCalls(calls.clone()));
            let axon = if compensated {
                prefix.then_compensated::<PrivateJumpInput, _, _>(
                    CountJumpCalls(calls.clone()),
                    CountJumpCalls(undos.clone()),
                )
            } else {
                prefix.then::<PrivateJumpInput, _>(CountJumpCalls(calls.clone()))
            };
            let mut bus = Bus::new();
            // A compensated chain also appends an undo node: target the second
            // business transition, not the final schematic node.
            let target = axon.schematic().nodes[2].id.clone();
            bus.insert(super::ManualJump {
                target_node: target.clone(),
                payload_override: Some(serde_json::json!("private-payload")),
            });
            let report = axon.execute(PrivateJumpInput, &(), &mut bus).await;
            match report {
                crate::ExecutionReport::Unpersisted {
                    result: Outcome::Emit(signal, payload),
                    ..
                } => {
                    assert_eq!(signal, "execution.jump.payload_error");
                    assert_eq!(
                        payload,
                        Some(
                            serde_json::json!({"error": "Manual jump payload could not be decoded"})
                        )
                    );
                }
                other => panic!("unexpected jump report: {other:?}"),
            }
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert_eq!(undos.load(std::sync::atomic::Ordering::SeqCst), 0);
            let jump = bus.read::<super::ManualJump>().unwrap();
            assert_eq!(jump.target_node, target);
            assert_eq!(
                jump.payload_override,
                Some(serde_json::json!("private-payload"))
            );
        }
        let logs = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("manual_jump_payload_decode"));
        assert!(!logs.contains("private-jump-decode-sentinel"));
        assert!(!logs.contains("private-payload"));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn persisted_jump_decode_error_does_not_certify_completion() {
        let logs = Arc::new(StdMutex::new(Vec::new()));
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || CapturedLogWriter(writer.clone()))
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        for case in 0..8 {
            let compensated = case & 1 != 0;
            let missing = case & 2 != 0;
            let cancellable = case & 4 != 0;
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let prefix = Axon::<PrivateJumpInput, PrivateJumpInput, String>::new("stored-jump")
                .with_saga_policy(ranvier_core::saga::SagaPolicy::Enabled)
                .then::<PrivateJumpInput, _>(CountJumpCalls(calls.clone()));
            let axon = if compensated {
                prefix.then_compensated::<PrivateJumpInput, _, _>(
                    CountJumpCalls(calls.clone()),
                    CountJumpCalls(undos.clone()),
                )
            } else {
                prefix.then::<PrivateJumpInput, _>(CountJumpCalls(calls.clone()))
            };
            let store = InMemoryPersistenceStore::new();
            let seed = crate::persistence::PersistenceEnvelope {
                trace_id: "stored-jump".into(),
                circuit: axon.schematic.name.clone(),
                schematic_version: axon.schematic.schema_version.clone(),
                event_sequence: 0,
                event_type: crate::PersistenceEventType::Enter,
                step: 0,
                node_id: None,
                outcome_kind: "Enter".into(),
                timestamp_ms: 0,
                payload_hash: None,
                payload: Some(super::enter_input_payload(
                    &serde_json::to_value(PrivateJumpInput).unwrap(),
                )),
            };
            store.append(seed.clone()).await.unwrap();
            let intervention = crate::persistence::Intervention {
                target_node: axon.schematic.nodes[2].id.clone(),
                payload_override: if missing {
                    None
                } else {
                    Some(serde_json::json!("private-payload"))
                },
                timestamp_ms: 17,
                expected_event_sequence: 1,
                operator: None,
            };
            store
                .save_intervention("stored-jump", intervention.clone())
                .await
                .unwrap();
            let mut bus = Bus::new();
            bus.insert(PersistenceTraceId::new("stored-jump"));
            bus.insert(PersistenceHandle::from_store(store.clone()));
            let blocked = if cancellable {
                matches!(
                    axon.execute_cancellable(
                        PrivateJumpInput,
                        &(),
                        &mut bus,
                        ranvier_core::cancellation::CancellationToken::new()
                    )
                    .await,
                    crate::ExecutionReport::BlockedBeforeEffect {
                        operation: crate::PersistenceOperation::RecoveryPayload,
                        effect: crate::EffectBoundary::NotInvoked,
                        ..
                    }
                )
            } else {
                matches!(
                    axon.execute(PrivateJumpInput, &(), &mut bus).await,
                    crate::ExecutionReport::BlockedBeforeEffect {
                        operation: crate::PersistenceOperation::RecoveryPayload,
                        effect: crate::EffectBoundary::NotInvoked,
                        ..
                    }
                )
            };
            assert!(blocked, "case {case}");
            assert!(bus.cancellation_token().is_none());
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert_eq!(undos.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert!(bus.read::<super::ManualJump>().is_none());
            let trace = store.load("stored-jump").await.unwrap().unwrap();
            assert_eq!(trace.interventions, vec![intervention]);
            assert_eq!(trace.events[0], seed);
            assert_eq!(trace.events.len(), 2); // seed plus this invocation's entry
            assert!(
                trace
                    .events
                    .iter()
                    .all(|event| event.outcome_kind == "Enter")
            );
            assert_eq!(trace.completion, None);
        }
        let logs = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
        assert!(logs.contains("manual_jump_payload_decode"));
        assert!(!logs.contains("private-jump-decode-sentinel"));
        assert!(!logs.contains("private-payload"));
    }

    impl io::Write for CapturedLogWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0
                .lock()
                .expect("log buffer lock")
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn persistence_store_errors_are_redacted_from_runtime_logs() {
        let log_buffer = Arc::new(StdMutex::new(Vec::new()));
        let writer_buffer = log_buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_target(false)
            .with_writer(move || CapturedLogWriter(writer_buffer.clone()))
            .finish();
        let handle =
            crate::persistence::PersistenceHandle::from_store(SecretFailingPersistenceStore);

        {
            let _guard = tracing::subscriber::set_default(subscriber);
            let _ = load_persistence_version(&handle, "trace-redacted").await;
            let append = persist_execution_event(
                &handle,
                "trace-redacted",
                "RedactedPersistenceTest",
                "1",
                1,
                None,
                "Next",
                None,
            )
            .await;
            let complete =
                persist_completion(&handle, "trace-redacted", CompletionState::Success).await;
            assert_eq!(
                append,
                crate::execution_report::StoreConfirmation::Unconfirmed
            );
            assert_eq!(
                complete,
                crate::execution_report::StoreConfirmation::Unconfirmed
            );
            let compensation_succeeded = run_compensation(
                &CompensationHandle::from_hook(SecretFailingCompensationHook),
                CompensationContext {
                    trace_id: "trace-redacted".to_string(),
                    circuit: "RedactedPersistenceTest".to_string(),
                    fault_kind: "Fault".to_string(),
                    fault_step: 2,
                    timestamp_ms: 0,
                    intent_sequence: None,
                },
                CompensationRetryPolicy::default(),
                None,
                None,
                None,
            )
            .await;
            assert!(!compensation_succeeded);
        }

        let output = String::from_utf8(log_buffer.lock().expect("log buffer lock").clone())
            .expect("captured tracing output is UTF-8");
        assert!(!output.contains(PERSISTENCE_ERROR_SENTINEL), "{output}");
        assert!(output.contains("store_operation=\"load\""), "{output}");
        assert!(output.contains("store_operation=\"append\""), "{output}");
        assert!(output.contains("store_operation=\"complete\""), "{output}");
        assert!(
            output.contains("failure_source=\"compensation_hook\""),
            "{output}"
        );
    }

    #[cfg(feature = "inspector")]
    struct MockAuditLogger {
        events: Arc<Mutex<Vec<InterventionEvent>>>,
    }

    #[cfg(feature = "inspector")]
    #[async_trait]
    impl AuditLogger for MockAuditLogger {
        async fn log_intervention(&self, event: InterventionEvent) -> Result<(), String> {
            self.events.lock().await.push(event);
            Ok(())
        }
    }

    /// M428 `STATE-QUERY-RESULT-CONTRACT-01`: the Axon state source keeps
    /// "no store", "no trace" and a stored trace apart and reports the
    /// revision an intervention binds to.
    #[cfg(feature = "inspector")]
    #[tokio::test]
    async fn state_query_distinguishes_missing_store_trace_and_reports_revision() {
        use ranvier_inspector::{StateInspector, StateQueryError, StateReconciliation};

        let without_store = Axon::<i32, i32, TestInfallible>::start("StateQuery").then(AddOne);
        assert_eq!(
            without_store.get_state("t").await.unwrap_err(),
            StateQueryError::NotConfigured
        );

        let store = InMemoryPersistenceStore::new();
        let axon = Axon::<i32, i32, TestInfallible>::start("StateQuery")
            .then(AddOne)
            .with_persistence_store(store.clone());
        assert_eq!(
            axon.get_state("state-query").await.unwrap_err(),
            StateQueryError::NotFound
        );

        store
            .append(crate::persistence::PersistenceEnvelope {
                trace_id: "state-query".to_string(),
                circuit: "StateQuery".to_string(),
                schematic_version: axon.schematic.schema_version.clone(),
                event_sequence: 0,
                event_type: crate::persistence::persistence_event_type_for("Enter", None),
                step: 0,
                node_id: None,
                outcome_kind: "Enter".to_string(),
                timestamp_ms: 0,
                payload_hash: None,
                payload: Some(super::enter_input_payload(&serde_json::json!(10))),
            })
            .await
            .unwrap();
        let snapshot = axon.get_state("state-query").await.unwrap();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.reconciliation, StateReconciliation::Open);
        assert_eq!(snapshot.trace["trace_id"], "state-query");
    }

    #[cfg(feature = "inspector")]
    #[tokio::test]
    async fn execute_logs_audit_events_for_intervention() {
        use ranvier_inspector::StateInspector;
        for outcome_kind in ["Enter", "Next"] {
            let trace_id = "test-audit-trace";
            let store_impl = InMemoryPersistenceStore::new();
            let events = Arc::new(Mutex::new(Vec::new()));
            let logger = MockAuditLogger {
                events: events.clone(),
            };

            let axon = Axon::<i32, i32, TestInfallible>::start("AuditTest")
                .then(AddOne)
                .with_persistence_store(store_impl.clone())
                .with_audit_logger(logger);

            let mut bus = Bus::new();
            bus.insert(PersistenceHandle::from_arc(Arc::new(store_impl.clone())));
            bus.insert(PersistenceTraceId::new(trace_id));
            let target_node_id = axon.schematic.nodes[0].id.clone();

            // 0. Save a valid entry so intervention has a target to attach to.
            store_impl
                .append(crate::persistence::PersistenceEnvelope {
                    trace_id: trace_id.to_string(),
                    circuit: "AuditTest".to_string(),
                    schematic_version: axon.schematic.schema_version.clone(),
                    event_sequence: 0,
                    event_type: crate::persistence::persistence_event_type_for(outcome_kind, None),
                    step: 0,
                    node_id: None,
                    outcome_kind: outcome_kind.to_string(),
                    timestamp_ms: 0,
                    payload_hash: None,
                    // The entry records the input that execute(10) continues with.
                    payload: (outcome_kind == "Enter")
                        .then(|| super::enter_input_payload(&serde_json::json!(10))),
                })
                .await
                .unwrap();

            // A trace that already ended (a domain `Next` without a node is a
            // terminal event) does not accept a manual resume command, and
            // nothing is logged or changed.
            if outcome_kind == "Next" {
                let before = store_impl.load(trace_id).await.unwrap().unwrap();
                let refused = axon
                    .force_resume(trace_id, &target_node_id, None, None)
                    .await
                    .unwrap_err();
                assert_eq!(refused, ranvier_inspector::InterventionError::TraceFinished);
                assert_eq!(store_impl.load(trace_id).await.unwrap().unwrap(), before);
                assert!(events.lock().await.is_empty());
                continue;
            }

            // 1. Trigger force_resume (should log ForceResume)
            // A caller that read an older revision is refused and nothing is
            // recorded; the current revision is accepted.
            assert_eq!(
                axon.force_resume(trace_id, &target_node_id, None, Some(7))
                    .await
                    .unwrap_err(),
                ranvier_inspector::InterventionError::StaleRevision {
                    expected: 7,
                    actual: 1
                }
            );
            assert_eq!(
                axon.force_resume(trace_id, &target_node_id, None, Some(1))
                    .await
                    .unwrap(),
                1
            );

            // 2. Execute (should log ApplyIntervention)
            assert!(matches!(
                axon.execute(10, &(), &mut bus).await,
                crate::ExecutionReport::Recorded {
                    result: Outcome::Next(11),
                    completion: crate::CompletionConfirmation::Confirmed,
                    ..
                }
            ));

            let recorded = events.lock().await;
            assert_eq!(
                recorded.len(),
                2,
                "Should have 2 audit events: ForceResume and ApplyIntervention"
            );
            assert!(matches!(
                &recorded[0],
                InterventionEvent::ForceResume { workflow_id, .. } if workflow_id == trace_id
            ));
            assert!(matches!(
                &recorded[1],
                InterventionEvent::ApplyIntervention { workflow_id, .. } if workflow_id == trace_id
            ));
        }
    }

    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
    pub enum TestInfallible {}

    #[test]
    fn inspector_enabled_flag_matrix() {
        assert!(inspector_enabled_from_value(None));
        assert!(inspector_enabled_from_value(Some("1")));
        assert!(inspector_enabled_from_value(Some("true")));
        assert!(inspector_enabled_from_value(Some("on")));
        assert!(!inspector_enabled_from_value(Some("0")));
        assert!(!inspector_enabled_from_value(Some("false")));
    }

    #[test]
    fn inspector_dev_mode_matrix() {
        assert!(inspector_dev_mode_from_value(None));
        assert!(inspector_dev_mode_from_value(Some("dev")));
        assert!(inspector_dev_mode_from_value(Some("staging")));
        assert!(!inspector_dev_mode_from_value(Some("prod")));
        assert!(!inspector_dev_mode_from_value(Some("production")));
    }

    #[test]
    fn adaptive_policy_force_export_matrix() {
        let next = Outcome::<(), &'static str>::Next(());
        let branch = Outcome::<(), &'static str>::Branch("declined".to_string(), None);
        let emit = Outcome::<(), &'static str>::Emit("audit".to_string(), None);
        let fault = Outcome::<(), &'static str>::Fault("boom");

        assert!(!should_force_export(&next, "off"));
        assert!(!should_force_export(&fault, "off"));

        assert!(!should_force_export(&branch, "fault_only"));
        assert!(should_force_export(&fault, "fault_only"));

        assert!(should_force_export(&branch, "fault_branch"));
        assert!(!should_force_export(&emit, "fault_branch"));
        assert!(should_force_export(&fault, "fault_branch"));

        assert!(should_force_export(&branch, "fault_branch_emit"));
        assert!(should_force_export(&emit, "fault_branch_emit"));
        assert!(should_force_export(&fault, "fault_branch_emit"));
    }

    #[test]
    fn sampling_and_adaptive_combination_decisions() {
        let bus_id = Uuid::nil();
        let next = Outcome::<(), &'static str>::Next(());
        let fault = Outcome::<(), &'static str>::Fault("boom");

        let sampled_never = sampled_by_bus_id(bus_id, 0.0);
        assert!(!sampled_never);
        assert!(!(sampled_never || should_force_export(&next, "off")));
        assert!(sampled_never || should_force_export(&fault, "fault_only"));

        let sampled_always = sampled_by_bus_id(bus_id, 1.0);
        assert!(sampled_always);
        assert!(sampled_always || should_force_export(&next, "off"));
        assert!(sampled_always || should_force_export(&fault, "off"));
    }

    #[derive(Clone)]
    struct AddOne;

    #[async_trait]
    impl Transition<i32, i32> for AddOne {
        type Error = TestInfallible;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state + 1)
        }
    }

    #[derive(Clone)]
    struct AlwaysFault;

    #[async_trait]
    impl Transition<i32, i32> for AlwaysFault {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            _state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Fault("boom".to_string())
        }
    }

    #[derive(Clone)]
    struct CapabilityGuarded;

    #[async_trait]
    impl Transition<(), ()> for CapabilityGuarded {
        type Error = String;
        type Resources = ();

        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            Some(BusAccessPolicy::allow_only(vec![BusTypeRef::of::<i32>()]))
        }

        async fn run(
            &self,
            _state: (),
            _resources: &Self::Resources,
            bus: &mut Bus,
        ) -> Outcome<(), Self::Error> {
            match bus.get::<String>() {
                Ok(_) => Outcome::Next(()),
                Err(err) => Outcome::Fault(err.to_string()),
            }
        }
    }

    #[derive(Clone)]
    struct RecordingCompensationHook {
        calls: Arc<Mutex<Vec<CompensationContext>>>,
        should_fail: bool,
    }

    #[async_trait]
    impl CompensationHook for RecordingCompensationHook {
        async fn compensate(&self, context: CompensationContext) -> Result<()> {
            self.calls.lock().await.push(context);
            if self.should_fail {
                return Err(anyhow::anyhow!("compensation failed"));
            }
            Ok(())
        }
    }

    #[derive(Clone)]
    struct FlakyCompensationHook {
        calls: Arc<Mutex<u32>>,
        failures_remaining: Arc<Mutex<u32>>,
    }

    #[async_trait]
    impl CompensationHook for FlakyCompensationHook {
        async fn compensate(&self, _context: CompensationContext) -> Result<()> {
            {
                let mut calls = self.calls.lock().await;
                *calls += 1;
            }
            let mut failures_remaining = self.failures_remaining.lock().await;
            if *failures_remaining > 0 {
                *failures_remaining -= 1;
                return Err(anyhow::anyhow!("transient compensation failure"));
            }
            Ok(())
        }
    }

    #[derive(Clone)]
    struct FailingCompensationIdempotencyStore {
        read_calls: Arc<Mutex<u32>>,
        write_calls: Arc<Mutex<u32>>,
    }

    #[async_trait]
    impl CompensationIdempotencyStore for FailingCompensationIdempotencyStore {
        async fn was_compensated(&self, _key: &str) -> Result<bool> {
            let mut read_calls = self.read_calls.lock().await;
            *read_calls += 1;
            Err(anyhow::anyhow!("forced idempotency read failure"))
        }

        async fn mark_compensated(&self, _key: &str) -> Result<()> {
            let mut write_calls = self.write_calls.lock().await;
            *write_calls += 1;
            Err(anyhow::anyhow!("forced idempotency write failure"))
        }
    }

    #[tokio::test]
    async fn execute_persists_success_trace_when_handle_exists() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-success"));

        let axon = Axon::<i32, i32, TestInfallible>::start("PersistSuccess").then(AddOne);
        let outcome = axon.execute(41, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(42)));

        let persisted = store_impl.load("trace-success").await.unwrap().unwrap();
        assert_eq!(persisted.events.len(), 4); // Enter + intent + step-level Next + final Next
        assert_eq!(persisted.events[0].outcome_kind, "Enter");
        assert_eq!(
            persisted.events[1].event_type,
            crate::PersistenceEventType::Intent
        );
        assert_eq!(persisted.events[2].outcome_kind, "Next"); // step-level
        assert_eq!(persisted.events[3].outcome_kind, "Next"); // final
        assert_eq!(persisted.completion, Some(CompletionState::Success));
    }

    #[tokio::test]
    async fn execute_persists_fault_completion_state() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-fault"));

        let axon = Axon::<i32, i32, String>::start("PersistFault").then(AlwaysFault);
        let outcome = axon.execute(41, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(msg) if msg == "boom"));

        let persisted = store_impl.load("trace-fault").await.unwrap().unwrap();
        assert_eq!(persisted.events.len(), 4); // Enter + intent + step Fault + final Fault
        assert_eq!(persisted.events[2].outcome_kind, "Fault"); // step-level
        assert_eq!(persisted.events[3].outcome_kind, "Fault"); // final
        assert_eq!(persisted.completion, Some(CompletionState::Fault));
    }

    #[tokio::test]
    async fn execute_respects_persistence_auto_complete_off() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-no-complete"));
        bus.insert(PersistenceAutoComplete(false));

        let axon = Axon::<i32, i32, TestInfallible>::start("PersistNoComplete").then(AddOne);
        let outcome = axon.execute(1, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::NotRequested,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(2)));

        let persisted = store_impl.load("trace-no-complete").await.unwrap().unwrap();
        assert_eq!(persisted.events.len(), 4); // Enter + intent + step-level Next + final Next
        assert_eq!(persisted.completion, None);
    }

    #[tokio::test]
    async fn fault_triggers_compensation_and_marks_compensated() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let compensation = RecordingCompensationHook {
            calls: calls.clone(),
            should_fail: false,
        };

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-compensated"));
        bus.insert(CompensationHandle::from_hook(compensation));

        let axon = Axon::<i32, i32, String>::start("CompensatedFault").then(AlwaysFault);
        let outcome = axon.execute(7, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(msg) if msg == "boom"));

        let persisted = store_impl.load("trace-compensated").await.unwrap().unwrap();
        assert_eq!(persisted.events.len(), 6); // Enter + transition pair + compensation pair + terminal
        assert_eq!(persisted.events[0].outcome_kind, "Enter");
        assert_eq!(
            persisted.events[1].event_type,
            crate::PersistenceEventType::Intent
        );
        assert_eq!(persisted.events[2].outcome_kind, "Fault"); // step-level
        assert_eq!(
            persisted.events[3].event_type,
            crate::PersistenceEventType::Intent
        );
        assert_eq!(
            persisted.events[4].event_type,
            crate::PersistenceEventType::Compensation
        );
        assert_eq!(persisted.events[5].outcome_kind, "Fault"); // final terminal
        assert_eq!(
            persisted.events[5].event_type,
            crate::PersistenceEventType::Terminal
        );
        assert_eq!(persisted.completion, Some(CompletionState::Compensated));

        let recorded = calls.lock().await;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].trace_id, "trace-compensated");
        assert_eq!(recorded[0].fault_kind, "Fault");
    }

    #[tokio::test]
    async fn failed_compensation_keeps_fault_result_unconfirmed() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let compensation = RecordingCompensationHook {
            calls: calls.clone(),
            should_fail: true,
        };

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-compensation-failed"));
        bus.insert(CompensationHandle::from_hook(compensation));

        let axon = Axon::<i32, i32, String>::start("CompensationFails").then(AlwaysFault);
        let outcome = axon.execute(7, &(), &mut bus).await;
        assert!(
            matches!(
                outcome,
                crate::ExecutionReport::Unconfirmed {
                    result: Outcome::Fault(ref message),
                    operation: crate::PersistenceOperation::PendingIntent,
                    effect: crate::EffectBoundary::MayHaveRun,
                    ..
                }
                if message == "boom"
            ),
            "unexpected execution report: {outcome:?}"
        );

        let persisted = store_impl
            .load("trace-compensation-failed")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persisted.events.len(), 4); // transition result, then unresolved compensation intent
        assert_eq!(
            persisted.events[3].event_type,
            crate::PersistenceEventType::Intent
        );
        assert_eq!(persisted.completion, None);

        let recorded = calls.lock().await;
        assert_eq!(recorded.len(), 1);
    }

    #[tokio::test]
    async fn compensation_retry_policy_succeeds_after_retries() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
        let calls = Arc::new(Mutex::new(0u32));
        let failures_remaining = Arc::new(Mutex::new(2u32));
        let compensation = FlakyCompensationHook {
            calls: calls.clone(),
            failures_remaining,
        };

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-retry-success"));
        bus.insert(CompensationHandle::from_hook(compensation));
        bus.insert(CompensationRetryPolicy {
            max_attempts: 3,
            backoff_ms: 0,
        });

        let axon = Axon::<i32, i32, String>::start("CompensationRetry").then(AlwaysFault);
        let outcome = axon.execute(7, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(msg) if msg == "boom"));

        let persisted = store_impl
            .load("trace-retry-success")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persisted.completion, Some(CompletionState::Compensated));
        assert_eq!(
            persisted.events[persisted.events.len() - 2]
                .outcome_kind
                .as_str(),
            "Compensated"
        );
        assert_eq!(
            persisted.events.last().map(|event| event.event_type),
            Some(crate::PersistenceEventType::Terminal)
        );

        let attempt_count = calls.lock().await;
        assert_eq!(*attempt_count, 3);
    }

    #[tokio::test]
    async fn exhausted_compensation_trace_blocks_duplicate_execution() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let compensation = RecordingCompensationHook {
            calls: calls.clone(),
            should_fail: false,
        };
        let idempotency = InMemoryCompensationIdempotencyStore::new();

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-idempotent"));
        bus.insert(PersistenceAutoComplete(false));
        bus.insert(CompensationHandle::from_hook(compensation));
        bus.insert(CompensationIdempotencyHandle::from_store(idempotency));

        let axon = Axon::<i32, i32, String>::start("CompensationIdempotency").then(AlwaysFault);

        let outcome1 = axon.execute(7, &(), &mut bus).await;

        let crate::ExecutionReport::Recorded {
            result: outcome1,
            completion: crate::CompletionConfirmation::NotRequested,
            ..
        } = outcome1
        else {
            panic!("unexpected execution durability");
        };
        // The duplicate uses the trace's own input; a different input would be
        // refused earlier with ResumeInput.
        let outcome2 = axon.execute(7, &(), &mut bus).await;
        assert!(matches!(
            outcome2,
            crate::ExecutionReport::BlockedBeforeEffect {
                operation: crate::PersistenceOperation::Terminal,
                effect: crate::EffectBoundary::NotInvoked,
                ..
            }
        ));
        assert!(matches!(outcome1, Outcome::Fault(msg) if msg == "boom"));

        let persisted = store_impl.load("trace-idempotent").await.unwrap().unwrap();
        assert_eq!(persisted.completion, None);
        // The second invocation must not append to the exhausted trace.
        let compensated_count = persisted
            .events
            .iter()
            .filter(|e| e.outcome_kind == "Compensated")
            .count();
        assert_eq!(compensated_count, 1);

        let recorded = calls.lock().await;
        assert_eq!(recorded.len(), 1);
    }

    #[tokio::test]
    async fn compensation_idempotency_marker_skips_duplicate_hook_execution() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let compensation = RecordingCompensationHook {
            calls: calls.clone(),
            should_fail: false,
        };
        let idempotency = InMemoryCompensationIdempotencyStore::new();
        let context = CompensationContext {
            trace_id: "trace-idempotent".into(),
            circuit: "CompensationIdempotency".into(),
            fault_kind: "Fault".into(),
            fault_step: 1,
            timestamp_ms: 0,
            intent_sequence: None,
        };
        let key = crate::persistence::compensation_idempotency_key(&context);
        idempotency.mark_compensated(&key).await.unwrap();

        let completed = run_compensation(
            &CompensationHandle::from_hook(compensation),
            context,
            CompensationRetryPolicy::default(),
            Some(CompensationIdempotencyHandle::from_store(idempotency)),
            None,
            None,
        )
        .await;

        assert!(completed);
        assert!(calls.lock().await.is_empty());
    }

    #[tokio::test]
    async fn compensation_idempotency_read_failure_blocks_hook_without_success_claim() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let read_calls = Arc::new(Mutex::new(0u32));
        let write_calls = Arc::new(Mutex::new(0u32));
        let compensation = RecordingCompensationHook {
            calls: calls.clone(),
            should_fail: false,
        };
        let idempotency = FailingCompensationIdempotencyStore {
            read_calls: read_calls.clone(),
            write_calls: write_calls.clone(),
        };

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new("trace-idempotency-store-failure"));
        bus.insert(CompensationHandle::from_hook(compensation));
        bus.insert(CompensationIdempotencyHandle::from_store(idempotency));

        let axon = Axon::<i32, i32, String>::start("IdempotencyStoreFailure").then(AlwaysFault);
        let report = axon.execute(9, &(), &mut bus).await;
        let serialized_report = serde_json::to_string(&report).unwrap();
        assert!(!serialized_report.contains("forced idempotency read failure"));
        assert!(
            matches!(
                report,
                crate::ExecutionReport::Unconfirmed {
                    result: Outcome::Fault(ref message),
                    operation: crate::PersistenceOperation::CompensationRead,
                    effect: crate::EffectBoundary::MayHaveRun,
                    ..
                }
                if message == "boom"
            ),
            "unexpected execution report: {report:?}"
        );

        let persisted = store_impl
            .load("trace-idempotency-store-failure")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persisted.completion, None);
        assert_eq!(
            persisted.events.last().map(|e| e.outcome_kind.as_str()),
            Some("Intent")
        );

        let recorded = calls.lock().await;
        assert_eq!(recorded.len(), 0);
        assert_eq!(*read_calls.lock().await, 1);
        assert_eq!(*write_calls.lock().await, 0);
    }

    #[tokio::test]
    async fn transition_bus_policy_blocks_unauthorized_resource_access() {
        let mut bus = Bus::new();
        bus.insert(1_i32);
        bus.insert("secret".to_string());

        let axon = Axon::<(), (), String>::start("BusPolicy").then(CapabilityGuarded);
        let outcome = axon.execute((), &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        match outcome {
            Outcome::Fault(msg) => {
                assert!(msg.contains("Bus access denied"), "{msg}");
                assert!(msg.contains("CapabilityGuarded"), "{msg}");
                assert!(msg.contains("alloc::string::String"), "{msg}");
            }
            other => panic!("expected fault, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn execute_fails_on_version_mismatch_without_migration() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let trace_id = "v-mismatch";
        // Create an existing trace with an older version
        let old_envelope = crate::persistence::PersistenceEnvelope {
            trace_id: trace_id.to_string(),
            circuit: "TestCircuit".to_string(),
            schematic_version: "0.9".to_string(),
            event_sequence: 0,
            event_type: crate::PersistenceEventType::Enter,
            step: 0,
            node_id: None,
            outcome_kind: "Enter".to_string(),
            timestamp_ms: 0,
            payload_hash: None,
            payload: None,
        };
        store_impl.append(old_envelope).await.unwrap();

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new(trace_id));

        // Current axon is version 1.0
        let axon = Axon::<i32, i32, TestInfallible>::new("TestCircuit").then(AddOne);
        let outcome = axon.execute(10, &(), &mut bus).await;
        let crate::ExecutionReport::NotRequested {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        if let Outcome::Emit(kind, _) = outcome {
            assert_eq!(kind, "execution.resumption.version_mismatch_failed");
        } else {
            panic!("Expected version mismatch emission, got {:?}", outcome);
        }
    }

    #[tokio::test]
    async fn execute_resumes_from_start_on_migration_strategy() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let trace_id = "v-migration";
        // Migration restarts from caller input despite a valid older result.
        // Missing results require reconciliation before migration is considered.
        let axon = Axon::<i32, i32, TestInfallible>::new("TestCircuit").then(AddOne);
        let node_id = axon.schematic.nodes[0].id.clone();
        let old_events = [
            crate::persistence::PersistenceEnvelope {
                trace_id: trace_id.to_string(),
                circuit: "TestCircuit".to_string(),
                schematic_version: "0.9".to_string(),
                event_sequence: 0,
                event_type: crate::PersistenceEventType::Enter,
                step: 0,
                node_id: None,
                outcome_kind: "Enter".to_string(),
                timestamp_ms: 0,
                payload_hash: None,
                payload: None,
            },
            crate::persistence::PersistenceEnvelope {
                trace_id: trace_id.to_string(),
                circuit: "TestCircuit".to_string(),
                schematic_version: "0.9".to_string(),
                event_sequence: 1,
                event_type: crate::PersistenceEventType::Intent,
                step: 5,
                node_id: Some(node_id.clone()),
                outcome_kind: "Intent".to_string(),
                timestamp_ms: 1,
                payload_hash: None,
                payload: Some(serde_json::json!({"input": 10})),
            },
            crate::persistence::PersistenceEnvelope {
                trace_id: trace_id.to_string(),
                circuit: "TestCircuit".to_string(),
                schematic_version: "0.9".to_string(),
                event_sequence: 2,
                event_type: crate::PersistenceEventType::Result,
                step: 5,
                node_id: Some(node_id),
                outcome_kind: "Next".to_string(),
                timestamp_ms: 2,
                payload_hash: None,
                payload: Some(serde_json::json!({"Next": 99})),
            },
        ];
        for event in old_events {
            store_impl.append(event).await.unwrap();
        }

        let mut registry = ranvier_core::schematic::MigrationRegistry::new("TestCircuit");
        registry.register(ranvier_core::schematic::SnapshotMigration {
            name: Some("v0.9 to current".to_string()),
            from_version: "0.9".to_string(),
            to_version: ranvier_core::schematic::SCHEMA_VERSION.to_string(),
            default_strategy: ranvier_core::schematic::MigrationStrategy::ResumeFromStart,
            node_mapping: std::collections::HashMap::new(),
            payload_mapper: None,
        });

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new(trace_id));
        bus.insert(registry);

        let outcome = axon.execute(10, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        // Should have resumed from start (step 0), resulting in 11
        assert!(matches!(outcome, Outcome::Next(11)));

        // Verify new event has current version
        let persisted = store_impl.load(trace_id).await.unwrap().unwrap();
        assert_eq!(
            persisted.schematic_version,
            ranvier_core::schematic::SCHEMA_VERSION
        );
    }

    #[tokio::test]
    async fn execute_applies_manual_intervention_jump_and_payload() {
        let store_impl = Arc::new(InMemoryPersistenceStore::new());
        let store_dyn: Arc<dyn PersistenceStore> = store_impl.clone();

        let trace_id = "intervention-test";
        // 1. Run a normal trace part-way
        let axon = Axon::<i32, i32, TestInfallible>::new("TestCircuit")
            .then(AddOne)
            .then(AddOne);

        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_arc(store_dyn));
        bus.insert(PersistenceTraceId::new(trace_id));

        // Save an intervention: Jump to the second 'AddOne' node (which has the label 'AddOne')
        // with a payload override of 100.
        // The first node is 'AddOne', the second is ALSO 'AddOne'.
        // Schematic position: 0=Ingress, 1=AddOne, 2=AddOne
        let _target_node_label = "AddOne";
        // To be precise, let's find the ID of the second node.
        let target_node_id = axon.schematic.nodes[2].id.clone();

        // Pre-seed an initial trace entry so save_intervention doesn't fail
        store_impl
            .append(crate::persistence::PersistenceEnvelope {
                trace_id: trace_id.to_string(),
                circuit: "TestCircuit".to_string(),
                schematic_version: ranvier_core::schematic::SCHEMA_VERSION.to_string(),
                event_sequence: 0,
                event_type: crate::PersistenceEventType::Enter,
                step: 0,
                node_id: None,
                outcome_kind: "Enter".to_string(),
                timestamp_ms: 0,
                payload_hash: None,
                payload: Some(super::enter_input_payload(&serde_json::json!(10))),
            })
            .await
            .unwrap();

        store_impl
            .save_intervention(
                trace_id,
                crate::persistence::Intervention {
                    target_node: target_node_id.clone(),
                    payload_override: Some(serde_json::json!(100)),
                    timestamp_ms: 0,
                    expected_event_sequence: 1,
                    operator: None,
                },
            )
            .await
            .unwrap();

        // 2. Execute. It should skip the first AddOne and use 100 for the second AddOne.
        // Result should be 100 + 1 = 101.
        let outcome = axon.execute(10, &(), &mut bus).await;
        let crate::ExecutionReport::Recorded {
            result: outcome,
            completion: crate::CompletionConfirmation::Confirmed,
            ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        match outcome {
            Outcome::Next(val) => assert_eq!(val, 101, "Should have used payload 100 and added 1"),
            other => panic!("Expected Outcome::Next(101), got {:?}", other),
        }

        // Verify the jump was logged in trace
        let persisted = store_impl.load(trace_id).await.unwrap().unwrap();
        // The last event should be from the jump target's execution.
        assert_eq!(persisted.interventions.len(), 1);
        assert_eq!(persisted.interventions[0].target_node, target_node_id);
    }

    // ── DLQ Retry Tests ──────────────────────────────────────────────

    /// A transition that fails a configurable number of times before succeeding.
    #[derive(Clone)]
    struct FailNThenSucceed {
        remaining: Arc<tokio::sync::Mutex<u32>>,
    }

    #[async_trait]
    impl Transition<i32, i32> for FailNThenSucceed {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            let mut rem = self.remaining.lock().await;
            if *rem > 0 {
                *rem -= 1;
                Outcome::Fault("transient failure".to_string())
            } else {
                Outcome::Next(state + 1)
            }
        }
    }

    /// A mock DLQ sink that records all dead letters.
    #[derive(Clone)]
    struct MockDlqSink {
        letters: Arc<tokio::sync::Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl DlqSink for MockDlqSink {
        async fn store_dead_letter(
            &self,
            workflow_id: &str,
            _circuit_label: &str,
            node_id: &str,
            error_msg: &str,
            _payload: &[u8],
        ) -> Result<(), String> {
            let entry = format!("{}:{}:{}", workflow_id, node_id, error_msg);
            self.letters.lock().await.push(entry);
            Ok(())
        }
    }

    #[derive(Clone, Debug, serde::Deserialize)]
    struct UnrestorableRetryInput(i32);

    impl serde::Serialize for UnrestorableRetryInput {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            if self.0 == 0 {
                return Err(serde::ser::Error::custom("input cannot be encoded"));
            }
            serializer.serialize_str("incompatible-input")
        }
    }

    #[derive(Clone)]
    struct UnrestorableRetryTransition(Arc<std::sync::atomic::AtomicU32>);

    #[async_trait]
    impl Transition<UnrestorableRetryInput, i32> for UnrestorableRetryTransition {
        type Error = String;
        type Resources = ();
        async fn run(
            &self,
            input: UnrestorableRetryInput,
            _: &(),
            _: &mut Bus,
        ) -> Outcome<i32, String> {
            assert!(input.0 == 7 || input.0 == 0);
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Outcome::Fault("original_fault".into())
        }
    }

    #[tokio::test]
    async fn retry_unrestorable_input_preserves_fault_and_actual_count() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon =
            Axon::<UnrestorableRetryInput, UnrestorableRetryInput, String>::start("unrestorable")
                .then(UnrestorableRetryTransition(calls.clone()))
                .with_dlq_policy(DlqPolicy::RetryThenDlq {
                    max_attempts: u32::MAX,
                    backoff_ms: u64::MAX,
                })
                .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let report = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            axon.execute(UnrestorableRetryInput(7), &(), &mut bus),
        )
        .await
        .unwrap();
        assert!(matches!(report, crate::ExecutionReport::Unpersisted {
            result: Outcome::Fault(error), .. } if error == "original_fault"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let timeline = bus.read::<Timeline>().unwrap();
        assert!(
            !timeline
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::NodeRetry { .. }))
        );
        assert!(timeline.events.iter().any(|event| matches!(
            event,
            TimelineEvent::DlqExhausted {
                total_attempts: 1,
                ..
            }
        )));
        assert_eq!(sink.letters.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn retry_snapshot_encoding_failure_does_not_fabricate_attempts() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon =
            Axon::<UnrestorableRetryInput, UnrestorableRetryInput, String>::start("unencodable")
                .then(UnrestorableRetryTransition(calls.clone()))
                .with_dlq_policy(DlqPolicy::RetryThenDlq {
                    max_attempts: 5,
                    backoff_ms: u64::MAX,
                })
                .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let report = axon.execute(UnrestorableRetryInput(0), &(), &mut bus).await;
        assert!(matches!(report, crate::ExecutionReport::Unpersisted {
            result: Outcome::Fault(error), .. } if error == "original_fault"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let timeline = bus.read::<Timeline>().unwrap();
        assert!(
            !timeline
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::NodeRetry { .. }))
        );
        assert!(timeline.events.iter().any(|event| matches!(
            event,
            TimelineEvent::DlqExhausted {
                total_attempts: 1,
                ..
            }
        )));
        assert_eq!(sink.letters.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn retry_zero_budget_still_reports_one_initial_invocation() {
        let remaining = Arc::new(tokio::sync::Mutex::new(2));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("zero-budget")
            .then(FailNThenSucceed {
                remaining: remaining.clone(),
            })
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 0,
                backoff_ms: u64::MAX,
            })
            .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let report = axon.execute(7, &(), &mut bus).await;
        assert!(matches!(report, crate::ExecutionReport::Unpersisted {
            result: Outcome::Fault(error), .. } if error == "transient failure"));
        assert_eq!(*remaining.lock().await, 1);
        let timeline = bus.read::<Timeline>().unwrap();
        assert!(
            !timeline
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::NodeRetry { .. }))
        );
        assert!(timeline.events.iter().any(|event| matches!(
            event,
            TimelineEvent::DlqExhausted {
                total_attempts: 1,
                ..
            }
        )));
        assert_eq!(sink.letters.lock().await.len(), 1);
    }

    #[derive(Clone)]
    struct CountCombinedRetry {
        calls: Arc<std::sync::atomic::AtomicU32>,
        failures: u32,
    }

    #[async_trait]
    impl Transition<i32, i32> for CountCombinedRetry {
        type Error = String;
        type Resources = ();
        async fn run(&self, input: i32, _: &(), _: &mut Bus) -> Outcome<i32, String> {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if call < self.failures {
                Outcome::Fault("combined_failure".into())
            } else {
                Outcome::Next(input + 1)
            }
        }
    }

    // Explicit per-node retry owns the invocation budget; DLQ is final-only.
    #[tokio::test]
    async fn retry_combined_policy_success_has_one_budget_and_no_dlq() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("combined-success")
            .then_with_retry(
                CountCombinedRetry {
                    calls: calls.clone(),
                    failures: 1,
                },
                crate::RetryPolicy::fixed(1, std::time::Duration::ZERO),
            )
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 2,
                backoff_ms: 0,
            })
            .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let report = axon.execute(7, &(), &mut bus).await;
        assert!(matches!(
            report,
            crate::ExecutionReport::Unpersisted {
                result: Outcome::Next(8),
                ..
            }
        ));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(sink.letters.lock().await.len(), 0);
        assert_eq!(
            bus.read::<Timeline>()
                .unwrap()
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    TimelineEvent::DlqExhausted {
                        total_attempts: 2,
                        ..
                    }
                ))
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn retry_combined_policy_failure_has_one_budget_and_one_dlq() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("combined-failure")
            .then_with_retry(
                CountCombinedRetry {
                    calls: calls.clone(),
                    failures: 10,
                },
                crate::RetryPolicy::fixed(1, std::time::Duration::ZERO),
            )
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 2,
                backoff_ms: 0,
            })
            .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let report = axon.execute(7, &(), &mut bus).await;
        assert!(matches!(report, crate::ExecutionReport::Unpersisted {
            result: Outcome::Fault(error), .. } if error == "combined_failure"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(sink.letters.lock().await.len(), 1);
        assert_eq!(
            bus.read::<Timeline>()
                .unwrap()
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    TimelineEvent::DlqExhausted {
                        total_attempts: 2,
                        ..
                    }
                ))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn retry_explicit_owner_does_not_change_following_nodes_policy() {
        let explicit_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let regular_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("scoped-budget")
            .then_with_retry(
                CountCombinedRetry {
                    calls: explicit_calls.clone(),
                    failures: 1,
                },
                crate::RetryPolicy::fixed(1, std::time::Duration::ZERO),
            )
            .then(CountCombinedRetry {
                calls: regular_calls.clone(),
                failures: 2,
            })
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 3,
                backoff_ms: 0,
            })
            .with_dlq_sink(sink.clone());
        let report = axon.execute(7, &(), &mut Bus::new()).await;
        assert!(matches!(
            report,
            crate::ExecutionReport::Unpersisted {
                result: Outcome::Next(9),
                ..
            }
        ));
        assert_eq!(explicit_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(regular_calls.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert!(sink.letters.lock().await.is_empty());
    }

    #[tokio::test]
    async fn retry_explicit_zero_budget_respects_all_dlq_dispositions() {
        for (policy, expected_letters) in [
            (DlqPolicy::Drop, 0),
            (DlqPolicy::SendToDlq, 1),
            (
                DlqPolicy::RetryThenDlq {
                    max_attempts: 5,
                    backoff_ms: u64::MAX,
                },
                1,
            ),
        ] {
            let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let sink = MockDlqSink {
                letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
            };
            let axon = Axon::<i32, i32, String>::start("zero-explicit-budget")
                .then_with_retry(
                    CountCombinedRetry {
                        calls: calls.clone(),
                        failures: 3,
                    },
                    crate::RetryPolicy::fixed(0, std::time::Duration::ZERO),
                )
                .with_dlq_policy(policy)
                .with_dlq_sink(sink.clone());
            let report = axon.execute(7, &(), &mut Bus::new()).await;
            assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                result: Outcome::Fault(error), .. } if error == "combined_failure"));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert_eq!(sink.letters.lock().await.len(), expected_letters);
        }
    }

    #[derive(Clone)]
    struct RetryControlExit {
        calls: Arc<std::sync::atomic::AtomicU32>,
        first_fault: bool,
        result: Outcome<i32, String>,
    }
    #[async_trait]
    impl Transition<i32, i32> for RetryControlExit {
        type Error = String;
        type Resources = ();
        async fn run(&self, _: i32, _: &(), _: &mut Bus) -> Outcome<i32, String> {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.first_fault && call == 0 {
                Outcome::Fault("transient".into())
            } else {
                self.result.clone()
            }
        }
    }

    #[tokio::test]
    async fn retry_control_exits_preserve_payload_and_stop_without_dlq() {
        let payload = Some(serde_json::json!({"marker": 7}));
        let outcomes = [
            Outcome::branch("exit", payload.clone()),
            Outcome::jump(uuid::Uuid::nil(), payload.clone()),
            Outcome::emit("exit", payload),
        ];
        for first_fault in [false, true] {
            for expected in &outcomes {
                let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let following = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let sink = MockDlqSink {
                    letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
                };
                let axon = Axon::<i32, i32, String>::start("retry-control-exit")
                    .then_with_retry(
                        RetryControlExit {
                            calls: calls.clone(),
                            first_fault,
                            result: expected.clone(),
                        },
                        crate::RetryPolicy::fixed(3, std::time::Duration::ZERO),
                    )
                    .then(CountCombinedRetry {
                        calls: following.clone(),
                        failures: 0,
                    })
                    .with_dlq_policy(DlqPolicy::RetryThenDlq {
                        max_attempts: 5,
                        backoff_ms: 0,
                    })
                    .with_dlq_sink(sink.clone());
                let mut bus = Bus::new();
                bus.insert(Timeline::new());
                let report = axon.execute(7, &(), &mut bus).await;
                let crate::ExecutionReport::Unpersisted { result, .. } = report else {
                    panic!("unexpected execution durability");
                };
                assert_eq!(
                    serde_json::to_value(&result).unwrap(),
                    serde_json::to_value(expected).unwrap()
                );
                assert_eq!(
                    calls.load(std::sync::atomic::Ordering::SeqCst),
                    if first_fault { 2 } else { 1 }
                );
                assert_eq!(following.load(std::sync::atomic::Ordering::SeqCst), 0);
                assert!(sink.letters.lock().await.is_empty());
                let timeline = bus.read::<Timeline>().unwrap();
                assert_eq!(
                    timeline
                        .events
                        .iter()
                        .filter(|event| matches!(event, TimelineEvent::NodeRetry { .. }))
                        .count(),
                    usize::from(first_fault)
                );
                assert!(
                    !timeline
                        .events
                        .iter()
                        .any(|event| matches!(event, TimelineEvent::DlqExhausted { .. }))
                );
            }
        }
    }

    #[derive(Clone)]
    struct NotifyRetryFault {
        calls: Arc<std::sync::atomic::AtomicU32>,
        ran: Arc<tokio::sync::Notify>,
    }
    #[async_trait]
    impl Transition<i32, i32> for NotifyRetryFault {
        type Error = String;
        type Resources = ();
        async fn run(&self, _: i32, _: &(), _: &mut Bus) -> Outcome<i32, String> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.ran.notify_one();
            Outcome::Fault("known_simulated_failure".into())
        }
    }

    #[tokio::test]
    async fn retry_cancel_during_backoff_does_not_invoke_or_send_dlq() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let ran = Arc::new(tokio::sync::Notify::new());
        let sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("cancel-retry-backoff")
            .then_with_retry(
                NotifyRetryFault {
                    calls: calls.clone(),
                    ran: ran.clone(),
                },
                crate::RetryPolicy::fixed(3, std::time::Duration::from_secs(60)),
            )
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 5,
                backoff_ms: 0,
            })
            .with_dlq_sink(sink.clone());
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        {
            let mut execution = Box::pin(axon.execute(7, &(), &mut bus));
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                tokio::select! {
                    _ = ran.notified() => {},
                    _ = &mut execution => panic!("execution finished before scheduled backoff"),
                }
            })
            .await
            .unwrap();
            // Drop the actual execution future while its retry timer is pending.
            drop(execution);
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(sink.letters.lock().await.is_empty());
        let timeline = bus.read::<Timeline>().unwrap();
        assert_eq!(
            timeline
                .events
                .iter()
                .filter(|event| matches!(
                    event,
                    TimelineEvent::NodeRetry {
                        backoff_ms: 60_000,
                        ..
                    }
                ))
                .count(),
            1
        );
        assert!(
            !timeline
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::DlqExhausted { .. }))
        );
        assert!(bus.read::<super::PersistenceTraceId>().is_none());
    }

    #[derive(Clone)]
    struct NestedRetryParent {
        calls: Arc<std::sync::atomic::AtomicU32>,
        child_calls: Arc<std::sync::atomic::AtomicU32>,
        child_sink: MockDlqSink,
    }
    #[async_trait]
    impl Transition<i32, i32> for NestedRetryParent {
        type Error = String;
        type Resources = ();
        async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let child = Axon::<i32, i32, String>::start("nested-retry-child")
                .then(CountCombinedRetry {
                    calls: self.child_calls.clone(),
                    failures: 2,
                })
                .with_dlq_policy(DlqPolicy::RetryThenDlq {
                    max_attempts: 3,
                    backoff_ms: 0,
                })
                .with_dlq_sink(self.child_sink.clone());
            let report = child.execute(input, &(), bus).await;
            assert!(matches!(
                report,
                crate::ExecutionReport::Unpersisted {
                    result: Outcome::Next(_),
                    ..
                }
            ));
            assert!(matches!(
                bus.read::<DlqPolicy>(),
                Some(DlqPolicy::SendToDlq)
            ));
            assert_eq!(
                bus.read::<ranvier_core::schematic::Schematic>()
                    .unwrap()
                    .name,
                "nested-retry-parent"
            );
            Outcome::Fault("parent_failure".into())
        }
    }
    #[tokio::test]
    async fn retry_nested_child_restores_parent_policy_sink_and_attribution() {
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let child_calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let parent_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let child_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };
        let axon = Axon::<i32, i32, String>::start("nested-retry-parent")
            .then_with_retry(
                NestedRetryParent {
                    calls: calls.clone(),
                    child_calls: child_calls.clone(),
                    child_sink: child_sink.clone(),
                },
                crate::RetryPolicy::fixed(1, std::time::Duration::ZERO),
            )
            .with_dlq_policy(DlqPolicy::SendToDlq)
            .with_dlq_sink(parent_sink.clone());
        let report = axon.execute(7, &(), &mut Bus::new()).await;
        assert!(matches!(report, crate::ExecutionReport::Unpersisted {
            result: Outcome::Fault(error), .. } if error == "parent_failure"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(child_calls.load(std::sync::atomic::Ordering::SeqCst), 4);
        assert_eq!(parent_sink.letters.lock().await.len(), 1);
        assert!(child_sink.letters.lock().await.is_empty());
    }

    #[derive(Clone)]
    struct RestrictedNestedParent;
    #[async_trait]
    impl Transition<i32, i32> for RestrictedNestedParent {
        type Error = String;
        type Resources = ();
        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()]))
        }
        async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
            if !matches!(
                bus.get::<String>(),
                Err(BusAccessError::Unauthorized { .. })
            ) {
                return Outcome::Fault("parent_guard_missing_before_child".into());
            }
            let child = Axon::<i32, i32, String>::start("restricted-parent-child").then(
                CountCombinedRetry {
                    calls: Arc::new(std::sync::atomic::AtomicU32::new(0)),
                    failures: 0,
                },
            );
            let report = child.execute(input, &(), bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: Outcome::Next(value),
                ..
            } = report
            else {
                return Outcome::Fault("child_execution_failed".into());
            };
            if !matches!(
                bus.get::<String>(),
                Err(BusAccessError::Unauthorized { .. })
            ) {
                return Outcome::Fault("parent_guard_lost_after_child".into());
            }
            Outcome::Next(value)
        }
    }
    #[tokio::test]
    async fn nested_execution_preserves_parent_bus_access_guard() {
        let mut bus = Bus::new();
        bus.insert("private-resource".to_string());
        let axon =
            Axon::<i32, i32, String>::start("restricted-parent").then(RestrictedNestedParent);
        let report = axon.execute(7, &(), &mut bus).await;
        assert!(
            matches!(
                report,
                crate::ExecutionReport::Unpersisted {
                    result: Outcome::Next(8),
                    ..
                }
            ),
            "nested execution must preserve parent access restrictions"
        );
        assert!(bus.get::<String>().is_ok());
    }

    #[derive(Clone)]
    struct NestedTerminalChild {
        panic: bool,
        entered: Arc<tokio::sync::Notify>,
        calls: Arc<std::sync::atomic::AtomicU32>,
    }
    #[async_trait]
    impl Transition<i32, i32> for NestedTerminalChild {
        type Error = String;
        type Resources = ();
        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            Some(BusAccessPolicy::allow_only(vec![
                BusTypeRef::of::<i32>(),
                BusTypeRef::of::<ranvier_core::iam::IamToken>(),
            ]))
        }
        async fn run(&self, _: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(matches!(
                bus.get::<String>(),
                Err(BusAccessError::Unauthorized { .. })
            ));
            bus.try_insert(ranvier_core::iam::IamToken(
                "child-terminal-fixture-token".into(),
            ))
            .unwrap();
            if self.panic {
                panic!("synthetic_nested_panic");
            }
            self.entered.notify_one();
            std::future::pending().await
        }
    }
    #[derive(Clone)]
    struct NestedIdentityVerifier(&'static str);
    #[async_trait]
    impl ranvier_core::iam::IamVerifier for NestedIdentityVerifier {
        async fn verify(
            &self,
            _: &str,
        ) -> Result<ranvier_core::iam::IamIdentity, ranvier_core::iam::IamError> {
            Ok(ranvier_core::iam::IamIdentity::new(self.0).with_role(self.0))
        }
    }
    #[derive(Clone)]
    struct NestedTerminalParent {
        panic: bool,
        calls: Arc<std::sync::atomic::AtomicU32>,
    }
    #[async_trait]
    impl Transition<i32, i32> for NestedTerminalParent {
        type Error = String;
        type Resources = ();
        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()]))
        }
        async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
            let parent_token = bus.read::<ranvier_core::iam::IamToken>().unwrap().0.clone();
            let parent_identity =
                serde_json::to_value(bus.read::<ranvier_core::iam::IamIdentity>().unwrap())
                    .unwrap();
            let parent_sink = bus.read::<Arc<dyn DlqSink>>().unwrap().clone();
            let parent_trace = bus
                .read::<crate::execution_observation::InvocationTrace>()
                .unwrap()
                .0
                .clone();
            let entered = Arc::new(tokio::sync::Notify::new());
            let child = Axon::<i32, i32, String>::start("nested-terminal-child")
                .with_iam(
                    ranvier_core::iam::IamPolicy::RequireIdentity,
                    NestedIdentityVerifier("child"),
                )
                .then(NestedTerminalChild {
                    panic: self.panic,
                    entered: entered.clone(),
                    calls: self.calls.clone(),
                });
            if self.panic {
                let report = child.execute(input, &(), bus).await;
                assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                    result: Outcome::Fault(error), .. } if error.contains("synthetic_nested_panic")));
            } else {
                use ranvier_core::cancellation::{CancellationReason, CancellationToken};
                let token = bus
                    .cancellation_token()
                    .map(CancellationToken::child_token)
                    .unwrap_or_default();
                let cancel = async {
                    entered.notified().await;
                    assert!(token.cancel(CancellationReason::Explicit));
                };
                let (report, ()) = tokio::join!(
                    child.execute_cancellable(input, &(), bus, token.clone()),
                    cancel
                );
                assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                    result: super::ExecutionTerminal::Cancelled(context), .. }
                    if context.reason == CancellationReason::Explicit));
                assert!(!bus.cancellation_token().unwrap().is_cancelled());
            }
            assert_eq!(
                bus.read::<ranvier_core::iam::IamToken>().unwrap().0,
                parent_token
            );
            assert_eq!(
                serde_json::to_value(bus.read::<ranvier_core::iam::IamIdentity>().unwrap())
                    .unwrap(),
                parent_identity
            );
            assert!(
                matches!(bus.get::<String>(), Err(BusAccessError::Unauthorized { transition, .. })
                if transition == "NestedTerminalParent")
            );
            assert!(matches!(
                bus.get_mut::<String>(),
                Err(BusAccessError::Unauthorized { .. })
            ));
            assert!(bus.remove::<String>().is_none());
            bus.insert("forbidden-overwrite".to_string());
            assert!(Arc::ptr_eq(
                bus.read::<Arc<dyn DlqSink>>().unwrap(),
                &parent_sink
            ));
            assert!(matches!(
                bus.read::<DlqPolicy>(),
                Some(DlqPolicy::SendToDlq)
            ));
            assert!(matches!(
                bus.read::<ranvier_core::saga::SagaPolicy>(),
                Some(ranvier_core::saga::SagaPolicy::Disabled)
            ));
            assert_eq!(
                bus.read::<ranvier_core::schematic::Schematic>()
                    .unwrap()
                    .name,
                "nested-terminal-parent"
            );
            assert_eq!(
                bus.read::<crate::execution_observation::InvocationTrace>()
                    .unwrap()
                    .0,
                parent_trace
            );
            Outcome::Next(input)
        }
    }
    #[tokio::test]
    async fn nested_panic_and_cooperative_cancel_restore_parent_execution_scope() {
        use ranvier_core::cancellation::CancellationToken;
        for panic in [false, true] {
            let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let sink = MockDlqSink {
                letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
            };
            let token = CancellationToken::new();
            let mut bus = Bus::new();
            bus.set_cancellation_token(token.clone());
            bus.insert("private".to_string());
            bus.insert(ranvier_core::iam::IamToken("fixture-token".into()));
            let axon = Axon::<i32, i32, String>::start("nested-terminal-parent")
                .with_iam(
                    ranvier_core::iam::IamPolicy::RequireIdentity,
                    NestedIdentityVerifier("parent"),
                )
                .then(NestedTerminalParent {
                    panic,
                    calls: calls.clone(),
                })
                .with_dlq_policy(DlqPolicy::SendToDlq)
                .with_dlq_sink(sink.clone());
            let report = tokio::time::timeout(
                std::time::Duration::from_secs(2),
                axon.execute(7, &(), &mut bus),
            )
            .await
            .unwrap();
            assert!(matches!(
                report,
                crate::ExecutionReport::Unpersisted {
                    result: Outcome::Next(7),
                    ..
                }
            ));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
            assert!(sink.letters.lock().await.is_empty());
            assert!(!token.is_cancelled());
            assert_eq!(bus.get::<String>().unwrap(), "private");
        }
    }

    #[tokio::test]
    async fn retry_then_dlq_retries_and_succeeds_before_exhaustion() {
        // Fail 2 times, succeed on 3rd attempt. Policy allows 5 attempts.
        let remaining = Arc::new(tokio::sync::Mutex::new(2u32));
        let trans = FailNThenSucceed { remaining };

        let dlq_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };

        let mut bus = Bus::new();
        bus.insert(Timeline::new());

        let axon = Axon::<i32, i32, String>::start("RetrySucceed")
            .then(trans)
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 5,
                backoff_ms: 1,
            })
            .with_dlq_sink(dlq_sink.clone());
        let outcome = axon.execute(10, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        // Should succeed (10 + 1 = 11)
        assert!(
            matches!(outcome, Outcome::Next(11)),
            "Expected Next(11), got {:?}",
            outcome
        );

        // No dead letters since it recovered
        let letters = dlq_sink.letters.lock().await;
        assert!(
            letters.is_empty(),
            "Should have 0 dead letters, got {}",
            letters.len()
        );

        // Timeline should contain NodeRetry events
        let timeline = bus.read::<Timeline>().unwrap();
        let retry_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeRetry { .. }))
            .count();
        assert_eq!(retry_count, 2, "Should have 2 retry events");
    }

    #[tokio::test]
    async fn retry_then_dlq_exhausts_retries_and_sends_to_dlq() {
        // Always fails. Policy allows 3 attempts (1 initial + 2 retries).
        let mut bus = Bus::new();
        bus.insert(Timeline::new());

        let dlq_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };

        let axon = Axon::<i32, i32, String>::start("RetryExhaust")
            .then(AlwaysFault)
            .with_dlq_policy(DlqPolicy::RetryThenDlq {
                max_attempts: 3,
                backoff_ms: 1,
            })
            .with_dlq_sink(dlq_sink.clone());
        let outcome = axon.execute(42, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        assert!(
            matches!(outcome, Outcome::Fault(ref msg) if msg == "boom"),
            "Expected Fault(boom), got {:?}",
            outcome
        );

        // Should have exactly 1 dead letter
        let letters = dlq_sink.letters.lock().await;
        assert_eq!(letters.len(), 1, "Should have 1 dead letter");

        // Timeline should have 2 retry events and 1 DlqExhausted event
        let timeline = bus.read::<Timeline>().unwrap();
        let retry_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeRetry { .. }))
            .count();
        let dlq_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::DlqExhausted { .. }))
            .count();
        assert_eq!(
            retry_count, 2,
            "Should have 2 retry events (attempts 2 and 3)"
        );
        assert_eq!(dlq_count, 1, "Should have 1 DlqExhausted event");
    }

    #[tokio::test]
    async fn send_to_dlq_policy_sends_immediately_without_retry() {
        let mut bus = Bus::new();
        bus.insert(Timeline::new());

        let dlq_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };

        let axon = Axon::<i32, i32, String>::start("SendDlq")
            .then(AlwaysFault)
            .with_dlq_policy(DlqPolicy::SendToDlq)
            .with_dlq_sink(dlq_sink.clone());
        let outcome = axon.execute(1, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        assert!(matches!(outcome, Outcome::Fault(_)));

        // Should have exactly 1 dead letter (immediate, no retries)
        let letters = dlq_sink.letters.lock().await;
        assert_eq!(letters.len(), 1);

        // No retry or DlqExhausted events
        let timeline = bus.read::<Timeline>().unwrap();
        let retry_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeRetry { .. }))
            .count();
        assert_eq!(retry_count, 0);
    }

    #[tokio::test]
    async fn drop_policy_does_not_send_to_dlq() {
        let mut bus = Bus::new();

        let dlq_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };

        let axon = Axon::<i32, i32, String>::start("DropDlq")
            .then(AlwaysFault)
            .with_dlq_policy(DlqPolicy::Drop)
            .with_dlq_sink(dlq_sink.clone());
        let outcome = axon.execute(1, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };

        assert!(matches!(outcome, Outcome::Fault(_)));

        // No dead letters
        let letters = dlq_sink.letters.lock().await;
        assert!(letters.is_empty());
    }

    #[tokio::test]
    async fn dynamic_policy_hot_reload_changes_dlq_behavior() {
        use ranvier_core::policy::DynamicPolicy;

        // Start with Drop policy (no DLQ)
        let (tx, dynamic) = DynamicPolicy::new(DlqPolicy::Drop);
        let dlq_sink = MockDlqSink {
            letters: Arc::new(tokio::sync::Mutex::new(Vec::new())),
        };

        let axon = Axon::<i32, i32, String>::start("DynamicDlq")
            .then(AlwaysFault)
            .with_dynamic_dlq_policy(dynamic)
            .with_dlq_sink(dlq_sink.clone());

        // First execution: Drop policy → no dead letters
        let mut bus = Bus::new();
        let outcome = axon.execute(1, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(_)));
        assert!(
            dlq_sink.letters.lock().await.is_empty(),
            "Drop policy should produce no DLQ entries"
        );

        // Hot-reload: switch to SendToDlq
        tx.send(DlqPolicy::SendToDlq).unwrap();

        // Second execution: SendToDlq policy → dead letter captured
        let mut bus2 = Bus::new();
        let outcome2 = axon.execute(2, &(), &mut bus2).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome2, ..
        } = outcome2
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome2, Outcome::Fault(_)));
        assert_eq!(
            dlq_sink.letters.lock().await.len(),
            1,
            "SendToDlq policy should produce 1 DLQ entry"
        );
    }

    #[tokio::test]
    async fn dynamic_saga_policy_hot_reload() {
        use ranvier_core::policy::DynamicPolicy;
        use ranvier_core::saga::SagaPolicy;

        // Start with Disabled saga
        let (tx, dynamic) = DynamicPolicy::new(SagaPolicy::Disabled);

        let axon = Axon::<i32, i32, TestInfallible>::start("DynamicSaga")
            .then(AddOne)
            .with_dynamic_saga_policy(dynamic);

        // First execution: Disabled → no SagaStack in bus
        let mut bus = Bus::new();
        let _outcome = axon.execute(1, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: _outcome, ..
        } = _outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(
            bus.read::<SagaStack>().is_none() || bus.read::<SagaStack>().unwrap().is_empty(),
            "SagaStack should be absent or empty when disabled"
        );

        // Hot-reload: enable saga
        tx.send(SagaPolicy::Enabled).unwrap();

        // Second execution: Enabled → SagaStack populated
        let mut bus2 = Bus::new();
        let _outcome2 = axon.execute(10, &(), &mut bus2).await;
        let crate::ExecutionReport::Unpersisted {
            result: _outcome2, ..
        } = _outcome2
        else {
            panic!("unexpected execution durability");
        };
        assert!(
            bus2.read::<SagaStack>().is_some(),
            "SagaStack should exist when saga is enabled"
        );
    }

    // ── IAM Boundary Tests ──────────────────────────────────────

    mod iam_tests {
        use super::*;
        use ranvier_core::iam::{IamError, IamIdentity, IamPolicy, IamToken, IamVerifier};

        /// Mock IamVerifier that returns a fixed identity.
        #[derive(Clone)]
        struct MockVerifier {
            identity: IamIdentity,
            should_fail: bool,
        }

        #[async_trait]
        impl IamVerifier for MockVerifier {
            async fn verify(&self, _token: &str) -> Result<IamIdentity, IamError> {
                if self.should_fail {
                    Err(IamError::InvalidToken("secret-verifier-detail".into()))
                } else {
                    Ok(self.identity.clone())
                }
            }
        }

        #[tokio::test(flavor = "current_thread")]
        async fn iam_denial_logs_and_payloads_redact_private_context() {
            // Tracing callsite interest is process-global. Other parallel tests
            // exercise these same IAM callsites without a subscriber; isolate
            // capture in a child harness while preserving the complete matrix.
            const ISOLATED: &str = "RANVIER_IAM_CAPTURE_ISOLATED";
            if std::env::var_os(ISOLATED).is_none() {
                let result = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "axon::tests::iam_tests::iam_denial_logs_and_payloads_redact_private_context", "--test-threads=1"])
                    .env(ISOLATED, "1")
                    .output().unwrap();
                assert!(
                    result.status.success(),
                    "isolated IAM capture failed: {} {}",
                    String::from_utf8_lossy(&result.stdout),
                    String::from_utf8_lossy(&result.stderr)
                );
                let transcript = String::from_utf8_lossy(&result.stdout);
                assert!(
                    transcript.contains("running 1 test")
                        && transcript.contains("1 passed; 0 failed"),
                    "isolated IAM capture must actually run exactly one passing test"
                );
                return;
            }

            use tracing::instrument::WithSubscriber;

            let logs = Arc::new(StdMutex::new(Vec::new()));
            let writer_logs = logs.clone();
            let subscriber = tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_target(false)
                .with_max_level(tracing::Level::TRACE)
                .with_writer(move || CapturedLogWriter(writer_logs.clone()))
                .finish();
            async {
                for cancellable in [false, true] {
                    for (policy, fail, token, shared, inherited, expected) in [
                        (
                            IamPolicy::RequireIdentity,
                            false,
                            None,
                            false,
                            false,
                            "iam.missing_token",
                        ),
                        (
                            IamPolicy::RequireIdentity,
                            true,
                            Some("private-token-marker"),
                            false,
                            false,
                            "iam.verification_failed",
                        ),
                        (
                            IamPolicy::RequireRole("private-role-marker".into()),
                            false,
                            Some("private-token-marker"),
                            false,
                            false,
                            "iam.policy_denied",
                        ),
                        (
                            IamPolicy::RequireIdentity,
                            false,
                            Some("private-token-marker"),
                            true,
                            false,
                            "iam.context_clear_failed",
                        ),
                        (
                            IamPolicy::RequireIdentity,
                            false,
                            Some("private-token-marker"),
                            true,
                            true,
                            "iam.context_clear_failed",
                        ),
                    ] {
                        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                        let axon = Axon::<i32, i32, String>::start("iam-private-context")
                            .with_iam(
                                policy,
                                MockVerifier {
                                    identity: IamIdentity::new("private-subject-marker")
                                        .with_role("private-claim-marker"),
                                    should_fail: fail,
                                },
                            )
                            .then(CountCombinedRetry {
                                calls: calls.clone(),
                                failures: 0,
                            });
                        let mut parent = Bus::new();
                        let old = IamIdentity::new("private-old-subject-marker");
                        if shared {
                            parent.insert_shared(old);
                        } else {
                            parent.insert(old);
                        }
                        let mut fork = if shared {
                            Some(parent.fork_for_parallel())
                        } else {
                            None
                        };
                        let bus = if inherited {
                            fork.as_mut().unwrap()
                        } else {
                            &mut parent
                        };
                        if let Some(token) = token {
                            bus.insert(IamToken(token.into()));
                        }
                        if cancellable {
                            let report = axon
                                .execute_cancellable(
                                    7,
                                    &(),
                                    bus,
                                    ranvier_core::cancellation::CancellationToken::new(),
                                )
                                .await;
                            assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                                result: crate::ExecutionTerminal::Outcome(Outcome::Emit(label, None)), ..
                            } if label == expected));
                            assert!(bus.cancellation_token().is_none());
                        } else {
                            let report = axon.execute(7, &(), bus).await;
                            assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                                result: Outcome::Emit(label, None), ..
                            } if label == expected));
                        }
                        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
                        if shared {
                            assert_eq!(
                                parent.read::<IamIdentity>().unwrap().subject,
                                "private-old-subject-marker"
                            );
                            assert_eq!(
                                fork.as_ref()
                                    .unwrap()
                                    .read::<IamIdentity>()
                                    .unwrap()
                                    .subject,
                                "private-old-subject-marker"
                            );
                        } else {
                            assert!(parent.read::<IamIdentity>().is_none());
                        }
                    }
                }
            }
            .with_subscriber(subscriber)
            .await;
            let output = String::from_utf8(logs.lock().unwrap().clone()).unwrap();
            for message in [
                "IAM policy requires token",
                "IAM token verification failed",
                "IAM policy enforcement failed",
            ] {
                assert!(
                    output.contains(message),
                    "missing operational message: {message}"
                );
            }
            for marker in [
                "private-token-marker",
                "private-role-marker",
                "private-subject-marker",
                "private-claim-marker",
                "private-old-subject-marker",
                "secret-verifier-detail",
            ] {
                assert!(
                    !output.contains(marker),
                    "private IAM marker leaked: {marker}"
                );
            }
        }

        #[derive(Clone)]
        struct VerifiedChildEffect {
            calls: Arc<std::sync::atomic::AtomicU32>,
        }
        #[async_trait]
        impl Transition<i32, i32> for VerifiedChildEffect {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                if bus.read::<IamIdentity>().map(|v| v.subject.as_str()) != Some("verified-child") {
                    return Outcome::Fault("child_identity_not_verified".into());
                }
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Outcome::Next(input + 1)
            }
        }
        #[derive(Clone)]
        struct NestedIamParent {
            present: bool,
            reject: bool,
        }
        #[async_trait]
        impl Transition<i32, i32> for NestedIamParent {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                let before = bus
                    .read::<IamIdentity>()
                    .map(|v| serde_json::to_value(v).unwrap());
                assert_eq!(before.is_some(), self.present);
                let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let child = Axon::<i32, i32, String>::start("nested-iam-child")
                    .with_iam(
                        IamPolicy::RequireIdentity,
                        MockVerifier {
                            identity: IamIdentity::new("verified-child").with_role("child"),
                            should_fail: self.reject,
                        },
                    )
                    .then(VerifiedChildEffect {
                        calls: calls.clone(),
                    });
                let report = child.execute(input, &(), bus).await;
                if self.reject {
                    assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                        result: Outcome::Emit(label, None), .. } if label == "iam.verification_failed"));
                } else {
                    assert!(matches!(
                        report,
                        crate::ExecutionReport::Unpersisted {
                            result: Outcome::Next(_),
                            ..
                        }
                    ));
                }
                assert_eq!(
                    calls.load(std::sync::atomic::Ordering::SeqCst),
                    if self.reject { 0 } else { 1 }
                );
                let after = bus
                    .read::<IamIdentity>()
                    .map(|v| serde_json::to_value(v).unwrap());
                if before != after {
                    return Outcome::Fault("parent_identity_scope_lost".into());
                }
                Outcome::Next(input)
            }
        }
        #[tokio::test]
        async fn nested_iam_preserves_parent_identity_and_absence() {
            for present in [true, false] {
                for reject in [false, true] {
                    let mut bus = Bus::new();
                    bus.insert(IamToken("fixture-token".into()));
                    let mut parent = Axon::<i32, i32, String>::start("nested-iam-parent");
                    if present {
                        parent = parent.with_iam(
                            IamPolicy::RequireIdentity,
                            MockVerifier {
                                identity: IamIdentity::new("verified-parent")
                                    .with_role("parent")
                                    .with_issuer("fixture-issuer")
                                    .with_claim("scope", serde_json::json!(["parent"])),
                                should_fail: false,
                            },
                        );
                    }
                    let report = parent
                        .then(NestedIamParent { present, reject })
                        .execute(7, &(), &mut bus)
                        .await;
                    assert!(
                        matches!(
                            report,
                            crate::ExecutionReport::Unpersisted {
                                result: Outcome::Next(7),
                                ..
                            }
                        ),
                        "nested IAM must preserve parent context (present={present}, reject={reject})"
                    );
                    assert_eq!(
                        bus.read::<IamIdentity>().map(|v| v.subject.as_str()),
                        if present {
                            Some("verified-parent")
                        } else {
                            None
                        }
                    );
                }
            }
        }

        #[derive(Clone)]
        struct ParentTokenVerifier;
        #[async_trait]
        impl IamVerifier for ParentTokenVerifier {
            async fn verify(&self, token: &str) -> Result<IamIdentity, IamError> {
                if token == "parent-fixture-token" {
                    Ok(IamIdentity::new("verified-parent"))
                } else {
                    Err(IamError::InvalidToken("fixture rejection".into()))
                }
            }
        }
        #[derive(Clone)]
        struct ChangeChildToken {
            remove: bool,
        }
        #[async_trait]
        impl Transition<i32, i32> for ChangeChildToken {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                if self.remove {
                    bus.remove::<IamToken>();
                } else {
                    bus.insert(IamToken("child-fixture-token".into()));
                }
                Outcome::Next(input)
            }
        }
        #[derive(Clone)]
        struct NestedTokenParent {
            present: bool,
            remove: bool,
            explicit_none: bool,
        }
        #[async_trait]
        impl Transition<i32, i32> for NestedTokenParent {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                let before = bus.read::<IamToken>().map(|t| t.0.clone());
                let mut child = Axon::<i32, i32, String>::start("child-token-change");
                if self.explicit_none {
                    child = child.with_iam(
                        IamPolicy::None,
                        MockVerifier {
                            identity: IamIdentity::new("must-not-verify"),
                            should_fail: true,
                        },
                    );
                }
                let report = child
                    .then(ChangeChildToken {
                        remove: self.remove,
                    })
                    .execute(input, &(), bus)
                    .await;
                assert!(matches!(
                    report,
                    crate::ExecutionReport::Unpersisted {
                        result: Outcome::Next(_),
                        ..
                    }
                ));
                if bus.read::<IamToken>().map(|t| t.0.clone()) != before {
                    return Outcome::Fault("parent_token_scope_lost".into());
                }
                let effects = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let report = Axon::<i32, i32, String>::start("following-parent-auth")
                    .with_iam(IamPolicy::RequireIdentity, ParentTokenVerifier)
                    .then(CountCombinedRetry {
                        calls: effects.clone(),
                        failures: 0,
                    })
                    .execute(input, &(), bus)
                    .await;
                if self.present {
                    assert!(matches!(
                        report,
                        crate::ExecutionReport::Unpersisted {
                            result: Outcome::Next(_),
                            ..
                        }
                    ));
                } else {
                    assert!(
                        matches!(report, crate::ExecutionReport::Unpersisted { result: Outcome::Emit(label, None), .. } if label == "iam.missing_token")
                    );
                }
                assert_eq!(
                    effects.load(std::sync::atomic::Ordering::SeqCst),
                    u32::from(self.present)
                );
                Outcome::Next(input)
            }
        }
        #[tokio::test]
        async fn nested_token_changes_do_not_reauthorize_following_parent_work() {
            for present in [false, true] {
                for remove in [false, true] {
                    for explicit_none in [false, true] {
                        let mut bus = Bus::new();
                        if present {
                            bus.insert(IamToken("parent-fixture-token".into()));
                        }
                        let report = Axon::<i32, i32, String>::start("parent-token-scope")
                            .then(NestedTokenParent {
                                present,
                                remove,
                                explicit_none,
                            })
                            .execute(7, &(), &mut bus)
                            .await;
                        assert!(
                            matches!(
                                report,
                                crate::ExecutionReport::Unpersisted {
                                    result: Outcome::Next(7),
                                    ..
                                }
                            ),
                            "nested token ownership failed (present={present}, remove={remove}, explicit_none={explicit_none})"
                        );
                        assert_eq!(
                            bus.read::<IamToken>().map(|t| t.0.as_str()),
                            if present {
                                Some("parent-fixture-token")
                            } else {
                                None
                            }
                        );
                        assert!(bus.read::<IamIdentity>().is_none());
                    }
                }
            }
        }

        #[derive(Clone)]
        struct PanicIamVerifier;
        #[async_trait]
        impl IamVerifier for PanicIamVerifier {
            async fn verify(&self, _: &str) -> Result<IamIdentity, IamError> {
                panic!("synthetic verifier panic");
            }
        }
        #[derive(Clone)]
        struct ScopedIdentityEffect {
            expected: &'static str,
            pending: bool,
            entered: Arc<tokio::sync::Notify>,
            calls: Arc<std::sync::atomic::AtomicU32>,
        }
        #[async_trait]
        impl Transition<i32, i32> for ScopedIdentityEffect {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                assert_eq!(bus.read::<IamIdentity>().unwrap().subject, self.expected);
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                bus.try_insert_shared(IamIdentity::new("child-local-change"))
                    .unwrap();
                bus.try_insert(IamToken("child-local-token".into()))
                    .unwrap();
                self.entered.notify_one();
                if self.pending {
                    std::future::pending().await
                } else {
                    Outcome::Next(input)
                }
            }
        }
        #[derive(Clone)]
        struct NestedTerminationParent {
            mode: u8,
        }
        #[async_trait]
        impl Transition<i32, i32> for NestedTerminationParent {
            type Error = String;
            type Resources = ();
            async fn run(&self, input: i32, _: &(), bus: &mut Bus) -> Outcome<i32, String> {
                use futures_util::FutureExt;
                let identity = serde_json::to_value(bus.read::<IamIdentity>().unwrap()).unwrap();
                let identity_ptr =
                    bus.read::<IamIdentity>().unwrap() as *const IamIdentity as usize;
                let token = bus.read::<IamToken>().unwrap().0.clone();
                let token_ptr = bus.read::<IamToken>().unwrap() as *const IamToken as usize;
                let entered = Arc::new(tokio::sync::Notify::new());
                let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let mut child = Axon::<i32, i32, String>::start("scope-terminal-child");
                match self.mode {
                    0 => child = child.with_iam(IamPolicy::RequireIdentity, PanicIamVerifier),
                    1 => {
                        child = child.with_iam(
                            IamPolicy::RequireIdentity,
                            MockVerifier {
                                identity: IamIdentity::new("verified-child"),
                                should_fail: false,
                            },
                        )
                    }
                    2 => {}
                    3 => child = child.with_iam(IamPolicy::None, PanicIamVerifier),
                    _ => unreachable!("test mode"),
                }
                let child = child.then(ScopedIdentityEffect {
                    expected: if self.mode == 1 {
                        "verified-child"
                    } else {
                        "verified-parent"
                    },
                    pending: self.mode == 1,
                    entered: entered.clone(),
                    calls: calls.clone(),
                });
                if self.mode == 0 {
                    let report = std::panic::AssertUnwindSafe(child.execute(input, &(), bus))
                        .catch_unwind()
                        .await
                        .expect("verifier panic must return a report");
                    assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                        result: Outcome::Emit(label, None), .. } if label == "iam.verifier_panicked"));
                } else if self.mode == 1 {
                    // Drop the actual child executor only after its domain
                    // transition entered and changed both context resources.
                    let future = child.execute(input, &(), bus);
                    tokio::pin!(future);
                    tokio::select! {
                        biased;
                        _ = &mut future => panic!("pending child unexpectedly completed"),
                        _ = entered.notified() => {},
                    }
                } else {
                    let report = child.execute(input, &(), bus).await;
                    assert!(matches!(
                        report,
                        crate::ExecutionReport::Unpersisted {
                            result: Outcome::Next(_),
                            ..
                        }
                    ));
                }
                assert_eq!(
                    calls.load(std::sync::atomic::Ordering::SeqCst),
                    if self.mode == 0 { 0 } else { 1 }
                );
                assert_eq!(
                    serde_json::to_value(bus.read::<IamIdentity>().unwrap()).unwrap(),
                    identity
                );
                assert_eq!(
                    bus.read::<IamIdentity>().unwrap() as *const IamIdentity as usize,
                    identity_ptr
                );
                assert_eq!(bus.read::<IamToken>().unwrap().0, token);
                assert_eq!(
                    bus.read::<IamToken>().unwrap() as *const IamToken as usize,
                    token_ptr
                );
                Outcome::Next(input)
            }
        }
        #[tokio::test]
        async fn nested_iam_verifier_panic_future_drop_and_delegation_restore_context() {
            for mode in 0..4 {
                let mut bus = Bus::new();
                bus.insert(IamToken("parent-fixture-token".into()));
                let report = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    Axon::<i32, i32, String>::start("scope-terminal-parent")
                        .with_iam(IamPolicy::RequireIdentity, ParentTokenVerifier)
                        .then(NestedTerminationParent { mode })
                        .execute(7, &(), &mut bus),
                )
                .await
                .unwrap();
                assert!(
                    matches!(
                        report,
                        crate::ExecutionReport::Unpersisted {
                            result: Outcome::Next(7),
                            ..
                        }
                    ),
                    "mode {mode}"
                );
                assert_eq!(
                    bus.read::<IamIdentity>().unwrap().subject,
                    "verified-parent"
                );
                assert_eq!(bus.read::<IamToken>().unwrap().0, "parent-fixture-token");
                assert!(
                    bus.read::<crate::execution_observation::InvocationTrace>()
                        .is_none()
                );
            }
        }

        #[tokio::test]
        async fn iam_verifier_panic_returns_fixed_terminal_before_effect_for_both_entries() {
            use futures_util::FutureExt;
            for cancellable in [false, true] {
                let mut bus = Bus::new();
                bus.insert(IamToken("fixture-token".into()));
                bus.insert(IamIdentity::new("stale-admin").with_role("admin"));
                let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let axon = Axon::<i32, i32, String>::start("verifier-panic-boundary")
                    .with_iam(IamPolicy::RequireIdentity, PanicIamVerifier)
                    .then(CountCombinedRetry {
                        calls: calls.clone(),
                        failures: 0,
                    });
                if cancellable {
                    let report = std::panic::AssertUnwindSafe(axon.execute_cancellable(
                        7,
                        &(),
                        &mut bus,
                        ranvier_core::cancellation::CancellationToken::new(),
                    ))
                    .catch_unwind()
                    .await
                    .unwrap();
                    assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                        result: crate::ExecutionTerminal::Outcome(Outcome::Emit(label, None)), ..
                    } if label == "iam.verifier_panicked"));
                } else {
                    let report = std::panic::AssertUnwindSafe(axon.execute(7, &(), &mut bus))
                        .catch_unwind()
                        .await
                        .unwrap();
                    assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                        result: Outcome::Emit(label, None), ..
                    } if label == "iam.verifier_panicked"));
                }
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
                assert!(bus.read::<IamIdentity>().is_none());
                assert!(
                    bus.read::<crate::execution_observation::InvocationTrace>()
                        .is_none()
                );
                assert!(bus.cancellation_token().is_none());
            }
        }

        #[tokio::test]
        async fn iam_rejected_requests_clear_previous_identity_without_effect() {
            for (policy, fail, token, expected) in [
                (IamPolicy::RequireIdentity, false, None, "iam.missing_token"),
                (
                    IamPolicy::RequireIdentity,
                    true,
                    Some("invalid"),
                    "iam.verification_failed",
                ),
                (
                    IamPolicy::RequireRole("admin".into()),
                    false,
                    Some("valid"),
                    "iam.policy_denied",
                ),
            ] {
                let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                let verifier = MockVerifier {
                    identity: IamIdentity::new("new-user").with_role("user"),
                    should_fail: fail,
                };
                let axon = Axon::<i32, i32, String>::start("required-iam-clear")
                    .with_iam(policy, verifier)
                    .then(CountCombinedRetry {
                        calls: calls.clone(),
                        failures: 0,
                    });
                let mut bus = Bus::new();
                bus.insert(IamIdentity::new("previous-admin").with_role("admin"));
                if let Some(token) = token {
                    bus.insert(IamToken(token.into()));
                }
                let report = axon.execute(7, &(), &mut bus).await;
                assert!(
                    matches!(report, crate::ExecutionReport::Unpersisted { result: Outcome::Emit(label, None), .. } if label == expected)
                );
                assert!(bus.read::<IamIdentity>().is_none());
                assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
            }
        }

        #[tokio::test]
        async fn iam_required_rejects_shared_identity_before_verification_or_effect() {
            struct NeverVerify;
            #[async_trait]
            impl IamVerifier for NeverVerify {
                async fn verify(&self, _: &str) -> Result<IamIdentity, IamError> {
                    panic!("unclearable request identity must reject before verification");
                }
            }
            for inherited in [false, true] {
                for token in [None, Some("valid"), Some("invalid")] {
                    let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
                    let axon = Axon::<i32, i32, String>::start("required-iam-shared")
                        .with_iam(IamPolicy::RequireIdentity, NeverVerify)
                        .then(CountCombinedRetry {
                            calls: calls.clone(),
                            failures: 0,
                        });
                    let mut parent = Bus::new();
                    parent.insert_shared(IamIdentity::new("previous-admin").with_role("admin"));
                    let mut fork = parent.fork_for_parallel();
                    let bus = if inherited { &mut fork } else { &mut parent };
                    if let Some(token) = token {
                        bus.insert(IamToken(token.into()));
                    }
                    let report = axon.execute(7, &(), bus).await;
                    assert!(matches!(report, crate::ExecutionReport::Unpersisted {
                        result: Outcome::Emit(label, None), ..
                    } if label == "iam.context_clear_failed"));
                    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
                    assert_eq!(
                        parent.read::<IamIdentity>().unwrap().subject,
                        "previous-admin"
                    );
                    assert_eq!(
                        fork.read::<IamIdentity>().unwrap().subject,
                        "previous-admin"
                    );
                }
            }
        }

        #[tokio::test]
        async fn iam_require_identity_passes_with_valid_token() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("alice").with_role("user"),
                should_fail: false,
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamTest")
                .with_iam(IamPolicy::RequireIdentity, verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            bus.insert(IamToken("valid-token".to_string()));
            let outcome = axon.execute(10, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            assert!(matches!(outcome, Outcome::Next(11)));
            // Verify IamIdentity was injected into Bus
            let identity = bus
                .read::<IamIdentity>()
                .expect("IamIdentity should be in Bus");
            assert_eq!(identity.subject, "alice");
        }

        #[tokio::test]
        async fn iam_require_identity_rejects_missing_token() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("ignored"),
                should_fail: false,
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamNoToken")
                .with_iam(IamPolicy::RequireIdentity, verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            // No IamToken inserted
            let outcome = axon.execute(10, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            // Should emit missing_token event
            match &outcome {
                Outcome::Emit(label, _) => {
                    assert_eq!(label, "iam.missing_token");
                }
                other => panic!("Expected Emit(iam.missing_token), got {:?}", other),
            }
        }

        #[tokio::test]
        async fn iam_rejects_failed_verification() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("ignored"),
                should_fail: true,
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamBadToken")
                .with_iam(IamPolicy::RequireIdentity, verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            bus.insert(IamToken("bad-token".to_string()));
            let outcome = axon.execute(10, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            match &outcome {
                Outcome::Emit(label, _) => {
                    assert_eq!(label, "iam.verification_failed");
                }
                other => panic!("Expected Emit(iam.verification_failed), got {:?}", other),
            }
        }

        #[tokio::test]
        async fn iam_require_role_passes_with_matching_role() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("bob").with_role("admin").with_role("user"),
                should_fail: false,
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamRole")
                .with_iam(IamPolicy::RequireRole("admin".into()), verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            bus.insert(IamToken("token".to_string()));
            let outcome = axon.execute(5, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            assert!(matches!(outcome, Outcome::Next(6)));
        }

        #[tokio::test]
        async fn iam_require_role_denies_without_role() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("carol").with_role("user"),
                should_fail: false,
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamRoleDeny")
                .with_iam(IamPolicy::RequireRole("admin".into()), verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            bus.insert(IamToken("token".to_string()));
            let outcome = axon.execute(5, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            match &outcome {
                Outcome::Emit(label, _) => {
                    assert_eq!(label, "iam.policy_denied");
                }
                other => panic!("Expected Emit(iam.policy_denied), got {:?}", other),
            }
        }

        #[tokio::test]
        async fn iam_policy_none_skips_verification() {
            let verifier = MockVerifier {
                identity: IamIdentity::new("ignored"),
                should_fail: true, // would fail if actually called
            };

            let axon = Axon::<i32, i32, TestInfallible>::new("IamNone")
                .with_iam(IamPolicy::None, verifier)
                .then(AddOne);

            let mut bus = Bus::new();
            // No token needed when policy is None
            let outcome = axon.execute(10, &(), &mut bus).await;
            let crate::ExecutionReport::Unpersisted {
                result: outcome, ..
            } = outcome
            else {
                panic!("unexpected execution durability");
            };

            assert!(matches!(outcome, Outcome::Next(11)));
        }
    }

    // ── Schema Propagation Tests (M201-RQ9, RQ12) ──────────────────

    #[derive(Clone)]
    struct SchemaTransition;

    #[async_trait]
    impl Transition<String, String> for SchemaTransition {
        type Error = String;
        type Resources = ();

        fn input_schema(&self) -> Option<serde_json::Value> {
            Some(serde_json::json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string" }
                }
            }))
        }

        async fn run(
            &self,
            state: String,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<String, Self::Error> {
            Outcome::Next(state)
        }
    }

    #[test]
    fn then_auto_populates_input_schema_from_transition() {
        let axon = Axon::<String, String, String>::new("SchemaTest").then(SchemaTransition);

        // The last node (added by .then()) should have input_schema
        let last_node = axon.schematic.nodes.last().unwrap();
        assert!(last_node.input_schema.is_some());
        let schema = last_node.input_schema.as_ref().unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"][0], "name");
    }

    #[test]
    fn then_leaves_input_schema_none_when_not_provided() {
        let axon = Axon::<i32, i32, TestInfallible>::new("NoSchema").then(AddOne);

        let last_node = axon.schematic.nodes.last().unwrap();
        assert!(last_node.input_schema.is_none());
    }

    #[test]
    fn with_input_schema_value_sets_on_last_node() {
        let schema = serde_json::json!({"type": "integer"});
        let axon = Axon::<i32, i32, TestInfallible>::new("ManualSchema")
            .then(AddOne)
            .with_input_schema_value(schema.clone());

        let last_node = axon.schematic.nodes.last().unwrap();
        assert_eq!(last_node.input_schema.as_ref().unwrap(), &schema);
    }

    #[test]
    fn with_output_schema_value_sets_on_last_node() {
        let schema = serde_json::json!({"type": "integer"});
        let axon = Axon::<i32, i32, TestInfallible>::new("OutputSchema")
            .then(AddOne)
            .with_output_schema_value(schema.clone());

        let last_node = axon.schematic.nodes.last().unwrap();
        assert_eq!(last_node.output_schema.as_ref().unwrap(), &schema);
    }

    #[test]
    fn schematic_export_includes_schema_fields() {
        let axon = Axon::<String, String, String>::new("ExportTest")
            .then(SchemaTransition)
            .with_output_schema_value(serde_json::json!({"type": "string"}));

        let json = serde_json::to_value(&axon.schematic).unwrap();
        let nodes = json["nodes"].as_array().unwrap();
        // Find the SchemaTransition node (last one)
        let last = nodes.last().unwrap();
        assert!(last.get("input_schema").is_some());
        assert_eq!(last["input_schema"]["type"], "object");
        assert_eq!(last["output_schema"]["type"], "string");
    }

    #[test]
    fn schematic_export_omits_schema_fields_when_none() {
        let axon = Axon::<i32, i32, TestInfallible>::new("NoSchemaExport").then(AddOne);

        let json = serde_json::to_value(&axon.schematic).unwrap();
        let nodes = json["nodes"].as_array().unwrap();
        let last = nodes.last().unwrap();
        let obj = last.as_object().unwrap();
        assert!(!obj.contains_key("input_schema"));
        assert!(!obj.contains_key("output_schema"));
    }

    #[test]
    fn schematic_json_roundtrip_preserves_schemas() {
        let axon = Axon::<String, String, String>::new("Roundtrip")
            .then(SchemaTransition)
            .with_output_schema_value(serde_json::json!({"type": "string"}));

        let json_str = serde_json::to_string(&axon.schematic).unwrap();
        let deserialized: ranvier_core::schematic::Schematic =
            serde_json::from_str(&json_str).unwrap();

        let last = deserialized.nodes.last().unwrap();
        assert!(last.input_schema.is_some());
        assert!(last.output_schema.is_some());
        assert_eq!(last.input_schema.as_ref().unwrap()["required"][0], "name");
        assert_eq!(last.output_schema.as_ref().unwrap()["type"], "string");
    }

    // Test transitions for new unit tests
    #[derive(Clone)]
    struct MultiplyByTwo;

    #[async_trait]
    impl Transition<i32, i32> for MultiplyByTwo {
        type Error = TestInfallible;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state * 2)
        }
    }

    #[derive(Clone)]
    struct AddTen;

    #[async_trait]
    impl Transition<i32, i32> for AddTen {
        type Error = TestInfallible;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state + 10)
        }
    }

    #[derive(Clone)]
    struct AddOneString;

    #[async_trait]
    impl Transition<i32, i32> for AddOneString {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state + 1)
        }
    }

    #[derive(Clone)]
    struct AddTenString;

    #[async_trait]
    impl Transition<i32, i32> for AddTenString {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            Outcome::Next(state + 10)
        }
    }

    #[tokio::test]
    async fn axon_single_step_chain_executes_and_returns_next() {
        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, TestInfallible>::start("SingleStep").then(AddOne);

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(6)));
    }

    #[tokio::test]
    async fn axon_three_step_chain_executes_in_order() {
        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, TestInfallible>::start("ThreeStep")
            .then(AddOne)
            .then(MultiplyByTwo)
            .then(AddTen);

        // Starting with 5: AddOne -> 6, MultiplyByTwo -> 12, AddTen -> 22
        let outcome = axon.execute(5, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(22)));
    }

    #[tokio::test]
    async fn axon_with_fault_in_middle_step_propagates_error() {
        let mut bus = Bus::new();

        // Create a 3-step chain where the middle step faults
        // Step 1: AddOneString (5 -> 6)
        // Step 2: AlwaysFault (should fault here)
        // Step 3: AddTenString (never reached)
        let axon = Axon::<i32, i32, String>::start("FaultInMiddle")
            .then(AddOneString)
            .then(AlwaysFault)
            .then(AddTenString);

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(msg) if msg == "boom"));
    }

    #[tokio::test]
    async fn fault_injects_transition_error_context_into_bus() {
        let mut bus = Bus::new();

        // 3-step chain: AddOneString → AlwaysFault → AddTenString
        let axon = Axon::<i32, i32, String>::start("my-pipeline")
            .then(AddOneString)
            .then(AlwaysFault)
            .then(AddTenString);

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Fault(_)));

        let ctx = bus
            .read::<ranvier_core::error::TransitionErrorContext>()
            .expect("TransitionErrorContext should be in Bus after fault");
        assert_eq!(ctx.pipeline_name, "my-pipeline");
        assert_eq!(ctx.transition_name, "AlwaysFault");
        assert_eq!(ctx.step_index, 2); // 0=ingress, 1=AddOneString, 2=AlwaysFault
    }

    #[test]
    fn axon_schematic_has_correct_node_count_after_chaining() {
        let axon = Axon::<i32, i32, TestInfallible>::start("NodeCount")
            .then(AddOne)
            .then(MultiplyByTwo)
            .then(AddTen);

        // Should have 4 nodes: ingress + 3 transitions
        assert_eq!(axon.schematic.nodes.len(), 4);
        assert_eq!(axon.schematic.name, "NodeCount");
    }

    #[tokio::test]
    async fn axon_execution_records_timeline_events() {
        let mut bus = Bus::new();
        bus.insert(Timeline::new());

        let axon = Axon::<i32, i32, TestInfallible>::start("TimelineTest")
            .then(AddOne)
            .then(MultiplyByTwo);

        let outcome = axon.execute(3, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(8))); // (3 + 1) * 2 = 8

        let timeline = bus.read::<Timeline>().unwrap();

        // Should have NodeEnter and NodeExit events
        let enter_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeEnter { .. }))
            .count();
        let exit_count = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeExit { .. }))
            .count();

        // Expect at least 1 enter and 1 exit (ingress node)
        assert!(enter_count >= 1, "Should have at least 1 NodeEnter event");
        assert!(exit_count >= 1, "Should have at least 1 NodeExit event");
    }

    // ── Parallel Step Tests (M231) ───────────────────────────────

    #[derive(Debug)]
    struct ParallelBranchWrite;

    #[derive(Clone)]
    struct InheritedContextProbe {
        seen: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl Transition<i32, i32> for InheritedContextProbe {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            use ranvier_core::iam::{IamIdentity, IamToken};
            use ranvier_core::tenant::TenantId;

            let identity = match bus.get::<IamIdentity>() {
                Ok(identity) if identity.subject == "parallel-user" => identity,
                _ => return Outcome::fault("missing inherited identity".to_string()),
            };
            if identity.roles != ["reviewer"] {
                return Outcome::fault("unexpected inherited role".to_string());
            }
            match bus.get::<TenantId>() {
                Ok(tenant) if tenant.as_str() == "tenant-a" => {}
                _ => return Outcome::fault("missing inherited tenant".to_string()),
            }
            if bus.read::<IamToken>().is_some() {
                return Outcome::fault("raw token must not be inherited".to_string());
            }
            if !matches!(
                bus.get_mut::<IamIdentity>(),
                Err(BusAccessError::Unauthorized { .. })
            ) {
                return Outcome::fault("inherited identity must be read-only".to_string());
            }

            bus.insert(ParallelBranchWrite);
            self.seen.fetch_add(1, Ordering::SeqCst);
            Outcome::next(state + 1)
        }
    }

    #[derive(Clone)]
    struct IsolatedContextProbe;

    #[async_trait]
    impl Transition<i32, i32> for IsolatedContextProbe {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            use ranvier_core::iam::IamIdentity;
            use ranvier_core::tenant::TenantId;

            if bus.read::<IamIdentity>().is_some() || bus.read::<TenantId>().is_some() {
                Outcome::fault("legacy parallel unexpectedly inherited context".to_string())
            } else {
                Outcome::next(state)
            }
        }
    }

    #[derive(Clone)]
    struct InheritedPolicyProbe;

    #[async_trait]
    impl Transition<i32, i32> for InheritedPolicyProbe {
        type Error = String;
        type Resources = ();

        fn bus_access_policy(&self) -> Option<BusAccessPolicy> {
            use ranvier_core::iam::IamIdentity;
            Some(BusAccessPolicy::allow_only(vec![BusTypeRef::of::<
                IamIdentity,
            >()]))
        }

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            use ranvier_core::iam::IamIdentity;
            use ranvier_core::tenant::TenantId;

            if bus.get::<IamIdentity>().is_err() {
                return Outcome::fault("allowed inherited identity missing".to_string());
            }
            if !matches!(
                bus.get::<TenantId>(),
                Err(BusAccessError::Unauthorized { .. })
            ) {
                return Outcome::fault("branch policy did not deny inherited tenant".to_string());
            }
            Outcome::next(state)
        }
    }

    #[derive(Clone)]
    struct DelayedParallelBranch {
        label: &'static str,
        delay_ms: u64,
    }

    #[async_trait]
    impl Transition<i32, i32> for DelayedParallelBranch {
        type Error = TestInfallible;
        type Resources = ();

        fn label(&self) -> String {
            self.label.to_string()
        }

        async fn run(
            &self,
            state: i32,
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<i32, Self::Error> {
            tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            Outcome::next(state)
        }
    }

    #[tokio::test]
    async fn parallel_legacy_api_remains_isolated() {
        use ranvier_core::iam::IamIdentity;
        use ranvier_core::tenant::TenantId;

        let mut bus = Bus::new();
        bus.provide_shared(IamIdentity::new("parallel-user"));
        bus.provide_shared(TenantId::new("tenant-a"));
        let axon = Axon::<i32, i32, String>::start("ParallelIsolated").parallel(
            vec![Arc::new(IsolatedContextProbe)],
            ParallelStrategy::AllMustSucceed,
        );

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(5)));
    }

    #[tokio::test]
    async fn parallel_inherits_explicit_auth_tenant_context_and_discards_writes() {
        use ranvier_core::iam::{IamIdentity, IamToken};
        use ranvier_core::tenant::TenantId;

        let seen = Arc::new(AtomicUsize::new(0));
        let mut bus = Bus::new();
        bus.provide_shared(IamIdentity::new("parallel-user").with_role("reviewer"));
        bus.provide_shared(TenantId::new("tenant-a"));
        bus.provide(IamToken("raw-secret".to_string()));
        let axon = Axon::<i32, i32, String>::start("ParallelInherited").parallel_with_bus_policy(
            vec![
                Arc::new(InheritedContextProbe {
                    seen: Arc::clone(&seen),
                }),
                Arc::new(InheritedContextProbe {
                    seen: Arc::clone(&seen),
                }),
            ],
            ParallelStrategy::AllMustSucceed,
            ParallelBusPolicy::InheritShared,
        );

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(6)));
        assert_eq!(seen.load(Ordering::SeqCst), 2);
        assert!(bus.read::<ParallelBranchWrite>().is_none());
        assert_eq!(
            bus.read::<IamIdentity>()
                .map(|identity| identity.subject.as_str()),
            Some("parallel-user")
        );
    }

    #[tokio::test]
    async fn parallel_branch_access_policy_applies_to_inherited_context() {
        use ranvier_core::iam::IamIdentity;
        use ranvier_core::tenant::TenantId;

        let mut bus = Bus::new();
        bus.provide_shared(IamIdentity::new("parallel-user"));
        bus.provide_shared(TenantId::new("tenant-a"));
        let axon = Axon::<i32, i32, String>::start("ParallelPolicy").parallel_with_bus_policy(
            vec![Arc::new(InheritedPolicyProbe)],
            ParallelStrategy::AllMustSucceed,
            ParallelBusPolicy::InheritShared,
        );

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(5)));
    }

    #[tokio::test]
    async fn parallel_timeline_uses_branch_node_identity_and_real_durations() {
        let mut bus = Bus::new();
        bus.insert(Timeline::new());
        let axon = Axon::<i32, i32, TestInfallible>::start("ParallelTiming")
            .parallel_with_bus_policy(
                vec![
                    Arc::new(DelayedParallelBranch {
                        label: "slow-branch",
                        delay_ms: 40,
                    }),
                    Arc::new(DelayedParallelBranch {
                        label: "fast-branch",
                        delay_ms: 5,
                    }),
                ],
                ParallelStrategy::AllMustSucceed,
                ParallelBusPolicy::Isolated,
            );
        let slow_id = axon
            .schematic
            .nodes
            .iter()
            .find(|node| node.label == "slow-branch")
            .map(|node| node.id.clone())
            .expect("slow branch schematic node");
        let fast_id = axon
            .schematic
            .nodes
            .iter()
            .find(|node| node.label == "fast-branch")
            .map(|node| node.id.clone())
            .expect("fast branch schematic node");

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(5)));
        let timeline = bus.read::<Timeline>().expect("parallel timeline");
        let branch_exit = |node_id: &str| {
            timeline.events.iter().find_map(|event| match event {
                TimelineEvent::NodeExit {
                    node_id: current,
                    duration_ms,
                    timestamp,
                    ..
                } if current == node_id => Some((*duration_ms, *timestamp)),
                _ => None,
            })
        };
        let branch_enter = |node_id: &str| {
            timeline.events.iter().find_map(|event| match event {
                TimelineEvent::NodeEnter {
                    node_id: current,
                    timestamp,
                    ..
                } if current == node_id => Some(*timestamp),
                _ => None,
            })
        };
        let (slow_duration, slow_exit) = branch_exit(&slow_id).expect("slow branch exit");
        let (fast_duration, fast_exit) = branch_exit(&fast_id).expect("fast branch exit");
        let slow_enter = branch_enter(&slow_id).expect("slow branch enter");
        let fast_enter = branch_enter(&fast_id).expect("fast branch enter");

        assert!(slow_duration >= 30, "slow duration was {slow_duration}ms");
        assert!(
            slow_duration > fast_duration,
            "slow={slow_duration}ms fast={fast_duration}ms"
        );
        assert!(slow_exit >= slow_enter);
        assert!(fast_exit >= fast_enter);
    }

    #[tokio::test]
    async fn parallel_all_succeed_returns_first_next() {
        use super::ParallelStrategy;

        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, TestInfallible>::start("ParallelAllSucceed").parallel(
            vec![
                Arc::new(AddOne)
                    as Arc<
                        dyn Transition<i32, i32, Resources = (), Error = TestInfallible>
                            + Send
                            + Sync,
                    >,
                Arc::new(MultiplyByTwo),
            ],
            ParallelStrategy::AllMustSucceed,
        );

        // Input 5: AddOne -> 6, MultiplyByTwo -> 10.
        // AllMustSucceed returns the first Next (AddOne = 6).
        let outcome = axon.execute(5, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(6)));
    }

    #[tokio::test]
    async fn parallel_all_must_succeed_returns_fault_when_any_fails() {
        use super::ParallelStrategy;

        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, String>::start("ParallelAllFault").parallel(
            vec![
                Arc::new(AddOneString)
                    as Arc<dyn Transition<i32, i32, Resources = (), Error = String> + Send + Sync>,
                Arc::new(AlwaysFault),
            ],
            ParallelStrategy::AllMustSucceed,
        );

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(
            matches!(outcome, Outcome::Fault(ref msg) if msg == "boom"),
            "Expected Fault(boom), got {:?}",
            outcome
        );
    }

    #[tokio::test]
    async fn parallel_any_can_fail_returns_success_despite_fault() {
        use super::ParallelStrategy;

        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, String>::start("ParallelAnyCanFail").parallel(
            vec![
                Arc::new(AlwaysFault)
                    as Arc<dyn Transition<i32, i32, Resources = (), Error = String> + Send + Sync>,
                Arc::new(AddOneString),
            ],
            ParallelStrategy::AnyCanFail,
        );

        // AlwaysFault faults, but AddOneString succeeds (5 + 1 = 6).
        let outcome = axon.execute(5, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(
            matches!(outcome, Outcome::Next(6)),
            "Expected Next(6), got {:?}",
            outcome
        );
    }

    #[tokio::test]
    async fn parallel_any_can_fail_all_fault_returns_first_fault() {
        use super::ParallelStrategy;

        #[derive(Clone)]
        struct AlwaysFault2;
        #[async_trait]
        impl Transition<i32, i32> for AlwaysFault2 {
            type Error = String;
            type Resources = ();
            async fn run(
                &self,
                _state: i32,
                _resources: &(),
                _bus: &mut Bus,
            ) -> Outcome<i32, String> {
                Outcome::Fault("boom2".to_string())
            }
        }

        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, String>::start("ParallelAllFault2").parallel(
            vec![
                Arc::new(AlwaysFault)
                    as Arc<dyn Transition<i32, i32, Resources = (), Error = String> + Send + Sync>,
                Arc::new(AlwaysFault2),
            ],
            ParallelStrategy::AnyCanFail,
        );

        let outcome = axon.execute(5, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        // Should return the first fault
        assert!(
            matches!(outcome, Outcome::Fault(ref msg) if msg == "boom"),
            "Expected Fault(boom), got {:?}",
            outcome
        );
    }

    #[test]
    fn parallel_schematic_has_fanout_fanin_nodes() {
        use super::ParallelStrategy;
        use ranvier_core::schematic::{EdgeType, NodeKind};

        let axon = Axon::<i32, i32, TestInfallible>::start("ParallelSchematic").parallel(
            vec![
                Arc::new(AddOne)
                    as Arc<
                        dyn Transition<i32, i32, Resources = (), Error = TestInfallible>
                            + Send
                            + Sync,
                    >,
                Arc::new(MultiplyByTwo),
                Arc::new(AddTen),
            ],
            ParallelStrategy::AllMustSucceed,
        );

        // Should have: Ingress + FanOut + 3 branch Atoms + FanIn = 6 nodes
        assert_eq!(axon.schematic.nodes.len(), 6);
        assert!(matches!(axon.schematic.nodes[1].kind, NodeKind::FanOut));
        assert!(matches!(axon.schematic.nodes[2].kind, NodeKind::Atom));
        assert!(matches!(axon.schematic.nodes[3].kind, NodeKind::Atom));
        assert!(matches!(axon.schematic.nodes[4].kind, NodeKind::Atom));
        assert!(matches!(axon.schematic.nodes[5].kind, NodeKind::FanIn));

        // Check FanOut description
        assert!(
            axon.schematic.nodes[1]
                .description
                .as_ref()
                .unwrap()
                .contains("3 branches")
        );

        // Check parallel edges from FanOut to branches
        let parallel_edges: Vec<_> = axon
            .schematic
            .edges
            .iter()
            .filter(|e| matches!(e.kind, EdgeType::Parallel))
            .collect();
        // 3 from FanOut->branches + 3 from branches->FanIn = 6
        assert_eq!(parallel_edges.len(), 6);
    }

    #[tokio::test]
    async fn parallel_then_chain_composes_correctly() {
        use super::ParallelStrategy;

        let mut bus = Bus::new();
        let axon = Axon::<i32, i32, TestInfallible>::start("ParallelThenChain")
            .then(AddOne)
            .parallel(
                vec![
                    Arc::new(AddOne)
                        as Arc<
                            dyn Transition<i32, i32, Resources = (), Error = TestInfallible>
                                + Send
                                + Sync,
                        >,
                    Arc::new(MultiplyByTwo),
                ],
                ParallelStrategy::AllMustSucceed,
            )
            .then(AddTen);

        // 5 -> AddOne -> 6 -> Parallel(AddOne=7, MultiplyByTwo=12) -> first=7 -> AddTen -> 17
        let outcome = axon.execute(5, &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(
            matches!(outcome, Outcome::Next(17)),
            "Expected Next(17), got {:?}",
            outcome
        );
    }

    #[tokio::test]
    async fn parallel_records_timeline_events() {
        use super::ParallelStrategy;
        use ranvier_core::timeline::TimelineEvent;

        let mut bus = Bus::new();
        bus.insert(Timeline::new());

        let axon = Axon::<i32, i32, TestInfallible>::start("ParallelTimeline").parallel(
            vec![
                Arc::new(AddOne)
                    as Arc<
                        dyn Transition<i32, i32, Resources = (), Error = TestInfallible>
                            + Send
                            + Sync,
                    >,
                Arc::new(MultiplyByTwo),
            ],
            ParallelStrategy::AllMustSucceed,
        );

        let outcome = axon.execute(3, &(), &mut bus).await;

        let crate::ExecutionReport::Unpersisted {
            result: outcome, ..
        } = outcome
        else {
            panic!("unexpected execution durability");
        };
        assert!(matches!(outcome, Outcome::Next(4)));

        let timeline = bus.read::<Timeline>().unwrap();

        // Check for FanOut enter/exit and FanIn enter/exit
        let fanout_enters = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeEnter { node_label, .. } if node_label == "FanOut"))
            .count();
        let fanin_enters = timeline
            .events
            .iter()
            .filter(|e| matches!(e, TimelineEvent::NodeEnter { node_label, .. } if node_label == "FanIn"))
            .count();

        assert_eq!(fanout_enters, 1, "Should have 1 FanOut enter");
        assert_eq!(fanin_enters, 1, "Should have 1 FanIn enter");
    }

    // ── Axon::simple() convenience constructor ───────────────────────────────

    #[derive(Clone)]
    struct Greet;

    #[async_trait]
    impl Transition<(), String> for Greet {
        type Error = String;
        type Resources = ();

        async fn run(
            &self,
            _state: (),
            _resources: &Self::Resources,
            _bus: &mut Bus,
        ) -> Outcome<String, Self::Error> {
            Outcome::Next("Hello from simple!".to_string())
        }
    }

    #[tokio::test]
    async fn axon_simple_creates_pipeline() {
        let axon = Axon::simple::<String>("SimpleTest").then(Greet);

        let mut bus = Bus::new();
        let result = axon.execute((), &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted { result, .. } = result else {
            panic!("unexpected execution durability");
        };

        match result {
            Outcome::Next(msg) => assert_eq!(msg, "Hello from simple!"),
            other => panic!("Expected Outcome::Next, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn axon_simple_equivalent_to_explicit() {
        // Axon::simple::<E>("label") should behave identically to Axon::<(), (), E>::new("label")
        let simple = Axon::simple::<String>("Equiv").then(Greet);
        let explicit = Axon::<(), (), String>::new("Equiv").then(Greet);

        let mut bus1 = Bus::new();
        let mut bus2 = Bus::new();

        let r1 = simple.execute((), &(), &mut bus1).await;

        let crate::ExecutionReport::Unpersisted { result: r1, .. } = r1 else {
            panic!("unexpected execution durability");
        };
        let r2 = explicit.execute((), &(), &mut bus2).await;
        let crate::ExecutionReport::Unpersisted { result: r2, .. } = r2 else {
            panic!("unexpected execution durability");
        };

        match (r1, r2) {
            (Outcome::Next(a), Outcome::Next(b)) => assert_eq!(a, b),
            _ => panic!("Both should produce Outcome::Next"),
        }
    }

    #[tokio::test]
    async fn then_fn_closure_transition() {
        let axon = Axon::simple::<String>("ClosureTest")
            .then_fn("to_greeting", |_input: (), _bus: &mut Bus| {
                Outcome::next("hello from closure".to_string())
            });

        let mut bus = Bus::new();
        let result = axon.execute((), &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted { result, .. } = result else {
            panic!("unexpected execution durability");
        };

        match result {
            Outcome::Next(msg) => assert_eq!(msg, "hello from closure"),
            other => panic!("Expected Outcome::Next, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn then_fn_reads_bus() {
        let axon = Axon::simple::<String>("BusReadClosure").then_fn(
            "check_score",
            |_input: (), bus: &mut Bus| {
                let score = bus.read::<u32>().copied().unwrap_or(0);
                if score > 75 {
                    Outcome::next("REJECTED".to_string())
                } else {
                    Outcome::next("APPROVED".to_string())
                }
            },
        );

        let mut bus = Bus::new();
        bus.insert(80u32);
        let result = axon.execute((), &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted { result, .. } = result else {
            panic!("unexpected execution durability");
        };
        match result {
            Outcome::Next(msg) => assert_eq!(msg, "REJECTED"),
            other => panic!("Expected REJECTED, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn then_fn_mixed_with_transition() {
        // Closure and macro Transition in the same chain
        let axon = Axon::simple::<String>("MixedPipeline")
            .then(Greet)
            .then_fn("uppercase", |input: String, _bus: &mut Bus| {
                Outcome::next(input.to_uppercase())
            });

        let mut bus = Bus::new();
        let result = axon.execute((), &(), &mut bus).await;
        let crate::ExecutionReport::Unpersisted { result, .. } = result else {
            panic!("unexpected execution durability");
        };
        match result {
            Outcome::Next(msg) => assert_eq!(msg, "HELLO FROM SIMPLE!"),
            other => panic!("Expected uppercase greeting, got {:?}", other),
        }
    }

    #[tokio::test]
    async fn then_fn_schematic_label() {
        let axon = Axon::simple::<String>("SchematicTest")
            .then_fn("my_custom_label", |_: (), _: &mut Bus| {
                Outcome::next("ok".to_string())
            });

        // Node 0 is the identity start node, node 1 is our closure
        assert_eq!(axon.schematic.nodes.len(), 2);
        assert_eq!(axon.schematic.nodes[1].label, "my_custom_label");
    }
}
