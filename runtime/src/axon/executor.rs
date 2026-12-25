use ranvier_core::bus::Bus;
use ranvier_core::cancellation::{CancellationContext, CancellationToken};
use ranvier_core::outcome::Outcome;
use ranvier_core::saga::{SagaPolicy, SagaStack};
use ranvier_core::telemetry::InterventionEvent;
use ranvier_core::timeline::{Timeline, TimelineEvent};
use serde::{Serialize, de::DeserializeOwned};
use std::panic::AssertUnwindSafe;
use tracing::Instrument;

use super::*;
use super::{
    ExecutionMode, ManualJump, ResumptionState, StartStep, compensation_auto_trigger,
    compensation_retry_policy, completion_from_outcome, ensure_timeline, extract_panic_message,
    load_persistence_version, maybe_export_timeline, now_ms, outcome_kind_name, outcome_target,
    outcome_type_name, persist_completion, persist_execution_event, persistence_auto_complete,
    persistence_trace_id, run_compensation, should_attach_timeline,
};

use crate::persistence::{
    CompensationContext, CompensationHandle, CompensationIdempotencyHandle, CompletionState,
    PersistenceHandle,
};

/// Apply the same configured IAM boundary before ordinary and streaming effects.
pub(crate) async fn check_iam_boundary(
    iam_handle: &Option<ranvier_core::iam::IamHandle>,
    bus: &mut Bus,
) -> Option<&'static str> {
    if let Some(iam) = iam_handle {
        use ranvier_core::iam::{IamIdentity, IamPolicy, IamToken, enforce_policy};

        if matches!(iam.policy, IamPolicy::None) {
            // No verification required — skip
        } else {
            // Required verification cannot reuse a previous request's identity.
            bus.remove::<IamIdentity>();
            if bus.has::<IamIdentity>() {
                return Some("iam.context_clear_failed");
            }
            let token = bus.read::<IamToken>().map(|t| t.0.clone());

            match token {
                Some(raw_token) => {
                    use futures_util::FutureExt as _;
                    let verification =
                        AssertUnwindSafe(async { iam.verifier.verify(&raw_token).await })
                            .catch_unwind()
                            .await;
                    match verification {
                        Ok(Ok(identity)) => {
                            if enforce_policy(&iam.policy, &identity).is_err() {
                                tracing::warn!("IAM policy enforcement failed");
                                return Some("iam.policy_denied");
                            }
                            // Insert verified identity into Bus for downstream access
                            if bus.try_insert_shared(identity).is_err() {
                                return Some("iam.context_write_denied");
                            }
                        }
                        Ok(Err(_)) => {
                            tracing::warn!("IAM token verification failed");
                            return Some("iam.verification_failed");
                        }
                        Err(_) => {
                            tracing::warn!("IAM verifier panicked");
                            return Some("iam.verifier_panicked");
                        }
                    }
                }
                None => {
                    tracing::warn!("IAM policy requires token but none found in Bus");
                    return Some("iam.missing_token");
                }
            }
        }
    }

    None
}

impl<In, Out, E, Res> Axon<In, Out, E, Res>
where
    In: Send + Sync + Serialize + DeserializeOwned + 'static,
    Out: Send + Sync + Serialize + DeserializeOwned + 'static,
    E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
    Res: Send + Sync + 'static,
{
    /// Execute a nested Axon with its own resources inside a supervised stream.
    ///
    /// Call this from a transition that runs under
    /// [`StreamSupervisor`](crate::streaming_supervisor::StreamSupervisor). The
    /// supervised root keeps `resources`, this graph's compensation handlers and
    /// any unfinished child compensation in custody, so they outlive the child
    /// call, a dropped consumer or an aborted task. Operator recovery runs them
    /// later through the stream's report handle.
    ///
    /// Outside a supervised stream nothing runs: the report is
    /// `Outcome::Emit("execution.owned_child_requires_supervisor", None)`. A plain
    /// nested `execute` with a different resource allocation inside a supervised
    /// stream is refused before effects with `execution.nested_resources_unowned`.
    /// The resources are not cloned.
    #[cfg(feature = "streaming")]
    pub async fn execute_owned_child(
        &self,
        input: In,
        resources: std::sync::Arc<Res>,
        bus: &mut Bus,
    ) -> crate::ExecutionReport<Outcome<Out, E>> {
        let mut scope = crate::nested_custody::OwnedResourceScope::begin(bus, resources.clone());
        if !scope.eligible {
            return crate::execution_observation::InvocationOwner::begin(scope.bus()).finish(
                Outcome::emit("execution.owned_child_requires_supervisor", None),
            );
        }
        self.execute(input, resources.as_ref(), scope.bus()).await
    }
    /// Cancellable variant of [`Self::execute_owned_child`].
    #[cfg(feature = "streaming")]
    pub async fn execute_owned_child_cancellable(
        &self,
        input: In,
        resources: std::sync::Arc<Res>,
        bus: &mut Bus,
        token: CancellationToken,
    ) -> crate::ExecutionReport<ExecutionTerminal<Out, E>> {
        let mut scope = crate::nested_custody::OwnedResourceScope::begin(bus, resources.clone());
        if !scope.eligible {
            return crate::execution_observation::InvocationOwner::begin(scope.bus()).finish(
                ExecutionTerminal::Outcome(Outcome::emit(
                    "execution.owned_child_requires_supervisor",
                    None,
                )),
            );
        }
        self.execute_cancellable(input, resources.as_ref(), scope.bus(), token)
            .await
    }
    /// Under a supervised stream, select a custody-owned copy of this graph and
    /// record its custody in a fresh child journal. Otherwise `Ok(None)`.
    fn select_owned_child(
        &self,
        resources: &Res,
        bus: &mut Bus,
    ) -> Result<Option<Self>, &'static str> {
        #[cfg(not(feature = "streaming"))]
        {
            // Required owned custody exists only under the streaming supervisor.
            let _ = (resources, bus);
            Ok(None)
        }
        #[cfg(feature = "streaming")]
        {
            let Some((graph, custody)) = self.prepare_supervised_child(resources, bus)? else {
                return Ok(None);
            };
            let journal = crate::SagaRollbackJournal::new(&persistence_trace_id(bus));
            journal.retain_custody(custody);
            journal.finish();
            bus.insert(journal);
            Ok(Some(graph))
        }
    }
    #[cfg(feature = "streaming")]
    fn prepare_supervised_child(
        &self,
        resources: &Res,
        bus: &Bus,
    ) -> Result<Option<(Self, crate::nested_custody::WeakCustody)>, &'static str> {
        use crate::nested_custody::{
            NestedCustodyRecord, NestedSagaCustody, OwnedResources, RequiredOwnedCustody,
        };
        if !bus.has::<RequiredOwnedCustody>()
            || !bus.has::<crate::execution_observation::ActiveObservation>()
        {
            return Ok(None);
        }
        let owned = bus
            .read::<OwnedResources<Res>>()
            .filter(|owned| std::ptr::eq(owned.0.as_ref(), resources))
            .ok_or("execution.nested_resources_unowned")?;
        let handlers = self
            .saga_compensation_registry
            .try_read()
            .map_err(|_| "execution.nested_registry_unavailable")?
            .handlers
            .clone();
        let mut graph = self.clone();
        graph.saga_compensation_registry = std::sync::Arc::new(std::sync::RwLock::new(
            ranvier_core::saga::SagaCompensationRegistry {
                handlers: handlers.clone(),
            },
        ));
        let custody = std::sync::Arc::new(NestedCustodyRecord(std::sync::Arc::new(
            NestedSagaCustody {
                resources: owned.0.clone(),
                handlers: ranvier_core::saga::SagaCompensationRegistry { handlers },
            },
        )));
        let retained = if let Some(store) = bus.read::<crate::nested_custody::CustodyStore>() {
            store.reserve(custody)?
        } else if let Some(client) = bus.read::<crate::nested_custody::WeakCustodyClient>() {
            client.reserve(custody)?
        } else {
            return Err("execution.nested_custody_unavailable");
        };
        Ok(Some((graph, retained)))
    }

    /// Execute with an explicit cooperative cancellation owner.
    ///
    /// Both execution paths return domain/infrastructure and durability reports. When
    /// cancellation wins, the in-flight executor future is dropped and this
    /// outer owner performs persistence and compensation cleanup before
    /// returning the structured terminal.
    pub async fn execute_cancellable(
        &self,
        input: In,
        resources: &Res,
        bus: &mut Bus,
        token: CancellationToken,
    ) -> crate::ExecutionReport<ExecutionTerminal<Out, E>> {
        let mut owner = crate::execution_observation::InvocationOwner::begin_with_store(
            bus,
            self.persistence_store.as_ref(),
        );
        let selected;
        let graph = match self.select_owned_child(resources, owner.bus()) {
            Ok(Some(graph)) => {
                selected = graph;
                &selected
            }
            Ok(None) => self,
            Err(signal) => {
                return owner.finish(ExecutionTerminal::Outcome(Outcome::emit(signal, None)));
            }
        };
        let terminal = graph
            .execute_terminal_domain(input, resources, owner.bus(), token)
            .await;
        owner.finish(terminal)
    }

    /// Shared cancellation owner for ordinary execution and typed stream handoff.
    async fn execute_terminal_domain(
        &self,
        input: In,
        resources: &Res,
        bus: &mut Bus,
        token: CancellationToken,
    ) -> ExecutionTerminal<Out, E> {
        bus.set_cancellation_token(token.clone());
        // Session owns InvocationTrace for both execution and cancellation
        // cleanup. Do not promote its generated identity to caller-owned
        // PersistenceTraceId: that would leak into later uses of this Bus.
        let caller_owned_timeline = bus.read::<Timeline>().is_some();
        // A pre-cancelled token wins before execute_domain checks the caller
        // input against a persisted trace, so cleanup repeats that check.
        let caller_input = if bus.has::<PersistenceHandle>() {
            super::caller_input_json(&input)
        } else {
            None
        };

        let race = {
            let execution = self.execute_domain(input, resources, bus);
            tokio::pin!(execution);
            tokio::select! {
                biased;
                context = token.cancelled() => Err(context),
                outcome = &mut execution => Ok(outcome),
            }
        };

        match race {
            Err(context) => {
                // Dropping the execution future releases its mutable Bus
                // borrow. A transition may have been dropped between
                // installing and clearing its access policy, so cleanup
                // explicitly restores framework access first.
                bus.clear_access_policy();
                // Cleanup is shielded from the workflow token that just won.
                // The caller still owns that original token and terminal
                // context; compensation code receives a fresh control plane
                // until an outer managed-drain deadline aborts this task.
                bus.set_cancellation_token(CancellationToken::new());
                self.finish_cancellation(resources, bus, context.clone(), caller_input)
                    .await;
                if !caller_owned_timeline {
                    let _ = bus.remove::<Timeline>();
                }
                ExecutionTerminal::Cancelled(context)
            }
            Ok(outcome) => ExecutionTerminal::Outcome(outcome),
        }
    }

    /// Execute a whole configured prefix and its initializer under one context
    /// owner. Under a configured store the stream effect is journaled with the
    /// schematic's stream node id (fallback `stream:<step>`).
    #[cfg(feature = "streaming")]
    pub(crate) async fn initialize_stream_node<Item, SErr, S>(
        &self,
        input: In,
        resources: &Res,
        bus: &mut Bus,
        streaming: &S,
        cancellation: Option<CancellationToken>,
        stream_node_id: Option<String>,
    ) -> crate::streaming_initialization::StreamInitializationReport<
        Out,
        crate::streaming_journal::InitializedStream<Item>,
        E,
    >
    where
        Item: Send + 'static,
        SErr: Send + Sync + std::fmt::Debug + 'static,
        S: ranvier_core::streaming::StreamingTransition<
                Out,
                Item = Item,
                Error = SErr,
                Resources = Res,
            >,
    {
        let mut owner = crate::execution_observation::InvocationOwner::begin_with_store(
            bus,
            self.persistence_store.as_ref(),
        );
        self.initialize_stream_in_scope_with_cleanup_grace(
            input,
            resources,
            &mut owner,
            streaming,
            cancellation,
            None,
            stream_node_id,
        )
        .await
    }

    /// Initialize without consuming/restoring the caller's invocation owner.
    /// The supervisor must retain this owner through consumption and cleanup.
    #[cfg(feature = "streaming")]
    pub(crate) async fn initialize_stream_in_scope_with_cleanup_grace<Item, SErr, S>(
        &self,
        input: In,
        resources: &Res,
        owner: &mut crate::execution_observation::InvocationOwner<'_>,
        streaming: &S,
        cancellation: Option<CancellationToken>,
        cleanup_grace: Option<std::time::Duration>,
        stream_node_id: Option<String>,
    ) -> crate::streaming_initialization::StreamInitializationReport<
        Out,
        crate::streaming_journal::InitializedStream<Item>,
        E,
    >
    where
        Item: Send + 'static,
        SErr: Send + Sync + std::fmt::Debug + 'static,
        S: ranvier_core::streaming::StreamingTransition<
                Out,
                Item = Item,
                Error = SErr,
                Resources = Res,
            >,
    {
        use crate::EffectBoundary;
        use crate::streaming_initialization::{
            StreamInitializationError, StreamInitializationReport, admit_prefix,
        };
        use futures_util::FutureExt as _;
        if let Some(grace) = cleanup_grace {
            if let Some(active) = owner
                .bus()
                .read::<crate::execution_observation::ActiveObservation>()
            {
                active.0.configure_cleanup(grace);
            }
        }
        use crate::streaming_journal::StreamEnd;
        // A configured store journals the stream node in the prefix's trace
        // (D-STREAM-DESIGN S1-S3). A prefix ending in Next leaves Terminal and
        // completion to the stream journal; any other end records its own.
        let stream_identity = self as *const Self as usize;
        let store_configured = owner.bus().has::<crate::PersistenceHandle>();
        if store_configured {
            owner
                .bus()
                .insert(super::DeferStreamTerminal(stream_identity));
        }
        let terminal = match &cancellation {
            Some(token) => {
                self.execute_terminal_domain(input, resources, owner.bus(), token.clone())
                    .await
            }
            None => {
                ExecutionTerminal::Outcome(self.execute_domain(input, resources, owner.bus()).await)
            }
        };
        // A pre-cancelled token can win before execute_domain consumes the request.
        if owner
            .bus()
            .read::<super::DeferStreamTerminal>()
            .is_some_and(|marker| marker.0 == stream_identity)
        {
            let _ = owner.bus().remove::<super::DeferStreamTerminal>();
        }
        // Snapshot while the prefix's IAM, Saga and other context are still owned.
        // Unknown acknowledgments and non-Next results retain their original typed value.
        let (output, prefix) = match admit_prefix(owner.prefix_report(terminal)) {
            Ok(accepted) => accepted,
            Err(prefix) => return StreamInitializationReport::Rejected { prefix },
        };
        let initialization_saga_enabled = owner
            .bus()
            .read::<SagaPolicy>()
            .is_some_and(|policy| *policy == SagaPolicy::Enabled);
        let journal = if store_configured {
            self.stream_journal(owner.bus(), stream_node_id)
        } else {
            None
        };
        if let Some(context) = cancellation.as_ref().and_then(CancellationToken::context) {
            let initialization_cleanup = self
                .cleanup_stream_initialization_with_grace(
                    resources,
                    owner.bus(),
                    initialization_saga_enabled,
                    cleanup_grace,
                )
                .await;
            // No stream Intent was written: only the deferred Terminal remains.
            if let Some(journal) = &journal
                && !Self::stream_journal_blocked(owner.bus())
            {
                let _ = journal.terminal(StreamEnd::InitCancelled).await;
            }
            return StreamInitializationReport::Cancelled {
                prefix: Self::refresh_stream_prefix(owner, prefix, journal.is_some()),
                context,
                initialization: EffectBoundary::NotInvoked,
                initialization_cleanup,
            };
        }
        if let Some(journal) = &journal {
            // S3: the initializer runs only after its Intent is acknowledged.
            // A failed Intent leaves no Terminal; the trace needs reconciliation.
            if !super::persist_effect_intent(
                &output,
                owner.bus(),
                journal.node_id(),
                journal.step(),
            )
            .await
            {
                // The prefix result is known even when no prefix effect ran;
                // keep it rather than reporting a result-less block.
                let cleanup = prefix.cleanup().cloned();
                let result = ExecutionTerminal::Outcome(Outcome::Next(output));
                let prefix = match owner.prefix_report(()) {
                    crate::ExecutionReport::BlockedBeforeEffect {
                        operation, effect, ..
                    }
                    | crate::ExecutionReport::Unconfirmed {
                        operation, effect, ..
                    } => crate::ExecutionReport::Unconfirmed {
                        result,
                        operation,
                        effect,
                        cleanup,
                    },
                    other => other.map_result(|()| result).with_cleanup(cleanup),
                };
                return StreamInitializationReport::Rejected { prefix };
            }
            if let Some(active) = owner
                .bus()
                .read::<crate::execution_observation::ActiveObservation>()
            {
                active.0.effect();
            }
        }
        let result = {
            // Construct the user future inside the unwind boundary: manual trait
            // implementations can panic before returning a future. Dropping this
            // owner still cannot await cleanup; panic hooks remain process policy.
            let initialization = async {
                AssertUnwindSafe(async {
                    streaming
                        .run_stream(output, resources, owner.bus())
                        .await
                        .map_err(|error| {
                            StreamInitializationError::Transition(format!("{error:?}"))
                        })
                })
                .catch_unwind()
                .await
                .unwrap_or(Err(StreamInitializationError::Panicked))
            };
            tokio::pin!(initialization);
            match &cancellation {
                Some(token) => tokio::select! {
                    biased;
                    context = token.cancelled() => Err(context),
                    result = &mut initialization => Ok(result),
                },
                None => Ok(initialization.await),
            }
        };
        let journaled = journal.is_some();
        match result {
            Ok(Ok(value)) => StreamInitializationReport::Ready {
                prefix: Self::refresh_stream_prefix(owner, prefix, journaled),
                value: crate::streaming_journal::InitializedStream {
                    source: value,
                    journal,
                },
            },
            Ok(Err(error)) => {
                let initialization_cleanup = self
                    .finish_unready_stream(
                        resources,
                        owner.bus(),
                        journal.as_ref(),
                        StreamEnd::InitFailed,
                        initialization_saga_enabled,
                        cleanup_grace,
                    )
                    .await;
                StreamInitializationReport::Failed {
                    prefix: Self::refresh_stream_prefix(owner, prefix, journaled),
                    error,
                    initialization: EffectBoundary::MayHaveRun,
                    initialization_cleanup,
                }
            }
            Err(context) => {
                let initialization_cleanup = self
                    .finish_unready_stream(
                        resources,
                        owner.bus(),
                        journal.as_ref(),
                        StreamEnd::InitCancelled,
                        initialization_saga_enabled,
                        cleanup_grace,
                    )
                    .await;
                StreamInitializationReport::Cancelled {
                    prefix: Self::refresh_stream_prefix(owner, prefix, journaled),
                    context,
                    initialization: EffectBoundary::MayHaveRun,
                    initialization_cleanup,
                }
            }
        }
    }

    /// Journal for the stream node at the step after the prefix graph.
    #[cfg(feature = "streaming")]
    fn stream_journal(
        &self,
        bus: &Bus,
        stream_node_id: Option<String>,
    ) -> Option<crate::streaming_journal::StreamJournal> {
        let handle = bus.read::<PersistenceHandle>()?.clone();
        // Same circuit identity as persist_effect_intent, which reads the Bus schematic.
        let (circuit, version) = bus
            .read::<ranvier_core::schematic::Schematic>()
            .map(|schematic| {
                (
                    schematic.name.clone(),
                    schematic.effective_version().to_owned(),
                )
            })
            .unwrap_or_else(|| {
                (
                    self.schematic.name.clone(),
                    self.schematic.effective_version().to_owned(),
                )
            });
        let step = u64::try_from(self.schematic.nodes.len()).unwrap_or(u64::MAX);
        Some(crate::streaming_journal::StreamJournal::new(
            handle,
            persistence_trace_id(bus),
            circuit,
            version,
            step,
            stream_node_id.unwrap_or_else(|| format!("stream:{step}")),
            persistence_auto_complete(bus),
        ))
    }

    /// An unacknowledged or failed earlier write forbids later terminal history.
    #[cfg(feature = "streaming")]
    fn stream_journal_blocked(bus: &Bus) -> bool {
        bus.read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.has_failure())
    }

    /// Prefix durability including the stream journal's initialization-phase
    /// writes, keeping the prefix's own cleanup snapshot.
    #[cfg(feature = "streaming")]
    fn refresh_stream_prefix(
        owner: &mut crate::execution_observation::InvocationOwner<'_>,
        prefix: crate::ExecutionReport<()>,
        journaled: bool,
    ) -> crate::ExecutionReport<()> {
        if !journaled {
            return prefix;
        }
        let cleanup = prefix.cleanup().cloned();
        owner.prefix_report(()).with_cleanup(cleanup)
    }

    /// Result before Saga cleanup, then Terminal (S4, S6). As in ordinary
    /// execution, compensation runs only after the faulting Result is confirmed.
    #[cfg(feature = "streaming")]
    async fn finish_unready_stream(
        &self,
        resources: &Res,
        bus: &mut Bus,
        journal: Option<&crate::streaming_journal::StreamJournal>,
        end: crate::streaming_journal::StreamEnd,
        saga_enabled: bool,
        grace: Option<std::time::Duration>,
    ) -> Option<crate::SagaRollbackReport> {
        let result_confirmed = match journal {
            Some(journal) => {
                journal.result(end, Some(0)).await
                    == crate::execution_report::StoreConfirmation::Confirmed
            }
            None => true,
        };
        if !result_confirmed {
            return None;
        }
        let cleanup = self
            .cleanup_stream_initialization_with_grace(resources, bus, saga_enabled, grace)
            .await;
        if let Some(journal) = journal
            && !Self::stream_journal_blocked(bus)
        {
            let _ = journal.terminal(end).await;
        }
        cleanup
    }

    /// A separate cooperative compensation budget; never reuse a cancelled workflow token.
    #[cfg(feature = "streaming")]
    pub(crate) async fn cleanup_stream_initialization_with_grace(
        &self,
        resources: &Res,
        bus: &mut Bus,
        enabled: bool,
        grace: Option<std::time::Duration>,
    ) -> Option<crate::SagaRollbackReport> {
        if !enabled {
            return None;
        }
        bus.clear_access_policy();
        bus.set_cancellation_token(CancellationToken::new());
        let trace = persistence_trace_id(bus);
        if let Some(grace) = grace {
            if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>() {
                active.0.configure_cleanup(grace);
            }
        }
        self.rollback_saga(resources, bus, &trace).await;
        // A panicked compensator may leave its access policy installed.
        bus.clear_access_policy();
        bus.read::<crate::SagaRollbackJournal>()
            .map(crate::SagaRollbackJournal::snapshot)
            .or_else(|| bus.read::<crate::SagaRollbackReport>().cloned())
    }

    /// Execute the Axon with the given input and resources.
    pub async fn execute(
        &self,
        input: In,
        resources: &Res,
        bus: &mut Bus,
    ) -> crate::ExecutionReport<Outcome<Out, E>> {
        let mut owner = crate::execution_observation::InvocationOwner::begin_with_store(
            bus,
            self.persistence_store.as_ref(),
        );
        let selected;
        let graph = match self.select_owned_child(resources, owner.bus()) {
            Ok(Some(graph)) => {
                selected = graph;
                &selected
            }
            Ok(None) => self,
            Err(signal) => return owner.finish(Outcome::emit(signal, None)),
        };
        let outcome = graph.execute_domain(input, resources, owner.bus()).await;
        owner.finish(outcome)
    }

    /// Runs the graph inside its `Circuit` span. The span covers trace loading,
    /// the `Enter` record and every path that is blocked before an effect, and
    /// stays open until the owning invocation records the execution report
    /// (`ranvier.persistence.report`) and drops the span.
    async fn execute_domain(&self, input: In, resources: &Res, bus: &mut Bus) -> Outcome<Out, E> {
        // Recorded only when the caller fixed a trace id: a generated one would
        // differ from the id the store uses.
        let stable_id = stable_trace_id(bus);
        let circuit_span = tracing::info_span!(
            "Circuit",
            ranvier.circuit = %self.schematic.name,
            ranvier.trace_id = stable_id.as_deref().unwrap_or(""),
            ranvier.schematic.version = %self.schematic.effective_version(),
            ranvier.resumed = false,
            ranvier.resume.from_step = tracing::field::Empty,
            ranvier.persistence.report = tracing::field::Empty,
            ranvier.outcome_kind = tracing::field::Empty,
            ranvier.outcome_target = tracing::field::Empty
        );
        bus.insert(crate::execution_observation::CircuitSpan {
            span: circuit_span.clone(),
            circuit: self.schematic.name.clone(),
        });
        self.execute_domain_in_span(input, resources, bus, circuit_span.clone())
            .instrument(circuit_span)
            .await
    }

    async fn execute_domain_in_span(
        &self,
        input: In,
        resources: &Res,
        bus: &mut Bus,
        circuit_span: tracing::Span,
    ) -> Outcome<Out, E> {
        // Consume a stream initializer's deferral only when it names this graph.
        #[cfg(feature = "streaming")]
        let defer_stream_terminal = match bus.read::<super::DeferStreamTerminal>() {
            Some(marker) if marker.0 == self as *const Self as usize => {
                let _ = bus.remove::<super::DeferStreamTerminal>();
                true
            }
            _ => false,
        };
        #[cfg(not(feature = "streaming"))]
        let defer_stream_terminal = false;
        #[allow(deprecated)]
        if let ExecutionMode::Singleton {
            lock_key,
            ttl_ms,
            lock_provider,
        } = &self.execution_mode
        {
            let trace_span = tracing::info_span!("Singleton Execution", key = %lock_key);
            let _enter = trace_span.enter();
            match lock_provider.try_acquire(lock_key, *ttl_ms).await {
                Ok(true) => {
                    tracing::debug!("Successfully acquired singleton lock: {}", lock_key);
                }
                Ok(false) => {
                    tracing::debug!(
                        "Singleton lock {} already held, aborting execution.",
                        lock_key
                    );
                    // Emit a specific event indicating skip
                    return Outcome::emit(
                        "execution.skipped.lock_held",
                        Some(serde_json::json!({
                            "lock_key": lock_key
                        })),
                    );
                }
                Err(e) => {
                    tracing::error!("Failed to check singleton lock {}: {:?}", lock_key, e);
                    return Outcome::emit(
                        "execution.skipped.lock_error",
                        Some(serde_json::json!({
                            "error": e.to_string()
                        })),
                    );
                }
            }
        }

        if let Some(event) = check_iam_boundary(&self.iam_handle, bus).await {
            return Outcome::emit(event, None);
        }

        let trace_id = persistence_trace_id(bus);
        let label = self.schematic.name.clone();

        // Inject DLQ config into Bus for step-level reporting
        if let Some(sink) = &self.dlq_sink {
            bus.insert(sink.clone());
        }
        // Prefer dynamic (hot-reloadable) policy if available, otherwise use static
        let effective_dlq_policy = self
            .dynamic_dlq_policy
            .as_ref()
            .map(|d| d.current())
            .unwrap_or_else(|| self.dlq_policy.clone());
        bus.insert(effective_dlq_policy);
        bus.insert(self.schematic.clone());
        let effective_saga_policy = self
            .dynamic_saga_policy
            .as_ref()
            .map(|d| d.current())
            .unwrap_or_else(|| self.saga_policy.clone());
        bus.insert(effective_saga_policy.clone());

        if effective_saga_policy == SagaPolicy::Enabled
            && bus.has::<SagaStack>()
            && bus.read_mut::<SagaStack>().is_none()
        {
            tracing::warn!("Saga context is not writable");
            return Outcome::emit("saga.context_readonly", None);
        }

        // Initialize Saga stack if enabled and not already present (e.g. from resumption)
        if effective_saga_policy == SagaPolicy::Enabled && bus.read::<SagaStack>().is_none() {
            bus.insert(SagaStack::new());
        }

        let persistence_handle = bus.read::<PersistenceHandle>().cloned();
        let compensation_handle = bus.read::<CompensationHandle>().cloned();
        let compensation_retry_policy = compensation_retry_policy(bus);
        let compensation_idempotency = bus.read::<CompensationIdempotencyHandle>().cloned();
        let version = self.schematic.effective_version().to_owned();
        let migration_registry = bus
            .read::<ranvier_core::schematic::MigrationRegistry>()
            .cloned();

        let caller_input = if persistence_handle.is_some() {
            super::caller_input_json(&input)
        } else {
            None
        };
        let mut finished = None;
        if let Some(handle) = persistence_handle.as_ref() {
            let (
                mut start_step,
                trace_version,
                intervention,
                last_node_id,
                mut last_payload,
                completion,
                origin,
            ) = match load_persistence_version(handle, &trace_id).await {
                Ok(cursor) => cursor,
                Err(error) => {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        let operation = if error.is::<RecoveryPayloadUnavailable>() {
                            crate::PersistenceOperation::RecoveryPayload
                        } else if error.is::<UnsupportedPersistenceFormat>() {
                            crate::PersistenceOperation::UnsupportedFormat
                        } else if error.is::<PendingPersistenceIntent>() {
                            crate::PersistenceOperation::PendingIntent
                        } else if error.is::<MissingPersistenceTerminal>() {
                            crate::PersistenceOperation::Terminal
                        } else {
                            crate::PersistenceOperation::Load
                        };
                        active.0.block(operation);
                    }
                    // Internal control signal is discarded by the blocking report.
                    return Outcome::emit("execution.persistence.load_unconfirmed", None);
                }
            };
            let has_persisted_trace = trace_version.is_some();
            let same_version = trace_version.as_deref() == Some(version.as_str());

            // Migration and interventions do not create a new execution identity.
            // An authoritative terminal trace cannot authorize further effects.
            if completion.is_some() {
                return Outcome::emit("execution.resumption.completed_trace", None);
            }

            // Stored checkpoints are authoritative: a trace is continued only
            // with the input that started it. A registered version migration
            // is the owner's authority and skips this check.
            if same_version {
                start_step = super::continuation_step(&self.schematic, start_step);
                if !origin.accepts(caller_input.as_ref()) {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active.0.block(crate::PersistenceOperation::ResumeInput);
                    }
                    return Outcome::emit("execution.resumption.input_mismatch", None);
                }
                // Only an entry marker was recorded: no effect has started, so
                // the trace restarts from the beginning with the same input.
                if !origin.has_progress && intervention.is_none() {
                    start_step = 0;
                    last_payload = None;
                }
            }

            if let Some(interv) = intervention {
                tracing::info!(
                    trace_id = %trace_id,
                    target_node = %interv.target_node,
                    "Applying manual intervention command"
                );

                // Find the step index for the target node
                if let Some(target_idx) = self
                    .schematic
                    .nodes
                    .iter()
                    .position(|n| n.id == interv.target_node || n.label == interv.target_node)
                {
                    tracing::info!(
                        trace_id = %trace_id,
                        target_node = %interv.target_node,
                        target_step = target_idx,
                        "Intervention: Jumping to target node"
                    );
                    start_step = target_idx as u64;

                    // Inject ManualJump into the bus so executors can handle skipping/payload overrides
                    bus.insert(ManualJump {
                        target_node: interv.target_node.clone(),
                        payload_override: interv.payload_override.clone(),
                    });

                    // Log audit event for intervention application
                    if let Some(sink) = self.audit_sink.as_ref() {
                        let event = InterventionEvent::ApplyIntervention {
                            workflow_id: trace_id.clone(),
                            node_id: interv.target_node.clone(),
                            timestamp: ranvier_core::timestamp::now(),
                            operator: interv
                                .operator
                                .clone()
                                .unwrap_or_else(|| "System".to_string()),
                            reason: Some(format!("target_step={target_idx}")),
                        };

                        let _ = sink.log_intervention(event).await;
                    }
                } else {
                    tracing::warn!(
                        trace_id = %trace_id,
                        target_node = %interv.target_node,
                        "Intervention target node not found in schematic; ignoring jump"
                    );
                }
            }

            if let Some(old_version) = trace_version
                && old_version != version
            {
                tracing::info!(
                    trace_id = %trace_id,
                    old_version = %old_version,
                    current_version = %version,
                    "Version mismatch detected during resumption"
                );

                // Try multi-hop migration path first, fall back to direct lookup
                let migration_path = migration_registry
                    .as_ref()
                    .and_then(|r| r.find_migration_path(&old_version, &version));

                let (final_migration, mapped_payload) = if let Some(path) = migration_path {
                    if path.is_empty() {
                        (None, last_payload.clone())
                    } else {
                        // Apply payload mappers along the migration chain
                        let mut payload = last_payload.clone();
                        for hop in &path {
                            if let (Some(mapper), Some(p)) = (&hop.payload_mapper, payload.as_ref())
                            {
                                match mapper.map_state(p) {
                                    Ok(mapped) => payload = Some(mapped),
                                    Err(e) => {
                                        tracing::error!(
                                            trace_id = %trace_id,
                                            from = %hop.from_version,
                                            to = %hop.to_version,
                                            error = %e,
                                            "Payload migration mapper failed"
                                        );
                                        return Outcome::emit(
                                            "execution.resumption.payload_migration_failed",
                                            Some(serde_json::json!({
                                                "trace_id": trace_id,
                                                "from": hop.from_version,
                                                "to": hop.to_version,
                                                "error": e.to_string()
                                            })),
                                        );
                                    }
                                }
                            }
                        }
                        let hops: Vec<String> = path
                            .iter()
                            .map(|h| format!("{}->{}", h.from_version, h.to_version))
                            .collect();
                        tracing::info!(trace_id = %trace_id, hops = ?hops, "Applied multi-hop migration path");
                        (path.last().copied(), payload)
                    }
                } else {
                    (None, last_payload.clone())
                };

                // Use the final migration in the path to determine strategy
                let migration = final_migration.or_else(|| {
                    migration_registry
                        .as_ref()
                        .and_then(|r| r.find_migration(&old_version, &version))
                });

                // Update last_payload with mapped version
                if mapped_payload.is_some() {
                    last_payload = mapped_payload;
                }

                let strategy = if let (Some(m), Some(node_id)) = (migration, last_node_id.as_ref())
                {
                    m.node_mapping
                        .get(node_id)
                        .cloned()
                        .unwrap_or(m.default_strategy.clone())
                } else {
                    migration
                        .map(|m| m.default_strategy.clone())
                        .unwrap_or(ranvier_core::schematic::MigrationStrategy::Fail)
                };

                match strategy {
                    ranvier_core::schematic::MigrationStrategy::ResumeFromStart => {
                        tracing::info!(trace_id = %trace_id, "Applying ResumeFromStart migration strategy");
                        start_step = 0;
                    }
                    ranvier_core::schematic::MigrationStrategy::MigrateActiveNode {
                        new_node_id,
                        ..
                    } => {
                        tracing::info!(trace_id = %trace_id, to_node = %new_node_id, "Applying MigrateActiveNode strategy");
                        if let Some(target_idx) = self
                            .schematic
                            .nodes
                            .iter()
                            .position(|n| n.id == new_node_id || n.label == new_node_id)
                        {
                            start_step = target_idx as u64;
                        } else {
                            tracing::warn!(trace_id = %trace_id, "MigrateActiveNode: target node {} not found", new_node_id);
                            return Outcome::emit(
                                "execution.resumption.migration_target_not_found",
                                Some(serde_json::json!({ "node_id": new_node_id })),
                            );
                        }
                    }
                    ranvier_core::schematic::MigrationStrategy::FallbackToNode(node_id) => {
                        tracing::info!(trace_id = %trace_id, to_node = %node_id, "Applying FallbackToNode strategy");
                        if let Some(target_idx) = self
                            .schematic
                            .nodes
                            .iter()
                            .position(|n| n.id == node_id || n.label == node_id)
                        {
                            start_step = target_idx as u64;
                        } else {
                            tracing::warn!(trace_id = %trace_id, "FallbackToNode: node {} not found", node_id);
                            return Outcome::emit(
                                "execution.resumption.migration_target_not_found",
                                Some(serde_json::json!({ "node_id": node_id })),
                            );
                        }
                    }
                    ranvier_core::schematic::MigrationStrategy::Fail => {
                        tracing::error!(trace_id = %trace_id, "Version mismatch: no migration path found. Failing resumption.");
                        return Outcome::emit(
                            "execution.resumption.version_mismatch_failed",
                            Some(serde_json::json!({
                                "trace_id": trace_id,
                                "old_version": old_version,
                                "current_version": version
                            })),
                        );
                    }
                    ranvier_core::schematic::MigrationStrategy::CompleteOnOldVersion => {
                        // This build cannot run the old graph. The trace stays
                        // untouched for a deployment of the old version (drain),
                        // and the refusal names both versions so routing can.
                        tracing::info!(trace_id = %trace_id, old_version = %old_version, "Trace belongs to the old version; leaving it for the old deployment");
                        return Outcome::emit(
                            "execution.resumption.complete_on_old_version",
                            Some(serde_json::json!({
                                "trace_id": trace_id,
                                "old_version": old_version,
                                "current_version": version
                            })),
                        );
                    }
                }
            }

            // A cursor beyond the current graph has no node at which to resume.
            // If the last step's result is recorded and only the terminal event
            // is missing, that result is the outcome and no node runs again.
            // Otherwise falling through would replay the whole executor and may
            // repeat effects. Preserve the trace for reconciliation until an
            // explicit migration/intervention selects a valid checkpoint.
            let beyond_the_graph = has_persisted_trace
                && usize::try_from(start_step)
                    .map_or(true, |step| step >= self.schematic.nodes.len());
            if beyond_the_graph && !defer_stream_terminal && same_version {
                match origin.finished(&self.schematic) {
                    Ok(outcome) => finished = outcome,
                    Err(_) => {
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active.0.block(crate::PersistenceOperation::RecoveryPayload);
                        }
                        return Outcome::emit("execution.persistence.load_unconfirmed", None);
                    }
                }
            }
            if beyond_the_graph && finished.is_none() {
                if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active.0.block(crate::PersistenceOperation::Terminal);
                }
                return Outcome::emit(
                    "execution.persistence.terminal_reconciliation_required",
                    None,
                );
            }

            // No step takes over at a compensation, at a branch of a parallel
            // section or at its join: the executor would run from the start
            // and repeat recorded effects. The same goes for a step without a
            // recorded input. The trace is left as it is for reconciliation.
            let no_input = last_payload.is_none() && bus.read::<ManualJump>().is_none();
            if start_step > 0
                && finished.is_none()
                && (no_input || !super::is_continuation_point(&self.schematic, start_step))
            {
                if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active.0.block(crate::PersistenceOperation::RecoveryPayload);
                }
                return Outcome::emit("execution.resumption.no_continuation_point", None);
            }

            // The steps that are not run again still have to be undone if a
            // later one fails. The nodes of another version's graph are not
            // the ones of this one, so a migrated trace starts without them.
            if start_step > 0
                && same_version
                && effective_saga_policy == SagaPolicy::Enabled
                && bus.read::<SagaStack>().is_some_and(SagaStack::is_empty)
            {
                let Ok(stack) = origin.saga_stack(&self.schematic, start_step) else {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active.0.block(crate::PersistenceOperation::RecoveryPayload);
                    }
                    return Outcome::emit("execution.resumption.no_compensation_input", None);
                };
                bus.insert(stack);
            }

            // A step-0 entry records the input that later continuations must
            // match. An input that cannot be encoded is recorded as absent: the
            // first effect intent then fails closed on the same encoding, and a
            // later continuation is refused for want of a recorded input.
            // Each run records its own W3C traceparent, so a resumed run can
            // link the spans of earlier runs of the same trace.
            let trace_context = bus.read::<crate::TraceContextHandle>().cloned();
            if start_step > 0 {
                circuit_span.record("ranvier.resumed", true);
                circuit_span.record("ranvier.resume.from_step", start_step);
            }
            if let Some(context) = trace_context.as_ref()
                && !origin.previous_traceparents.is_empty()
            {
                context
                    .provider()
                    .link_previous(&origin.previous_traceparents);
            }
            let traceparent = trace_context
                .as_ref()
                .and_then(|context| context.provider().current_traceparent());
            let entry_payload = super::enter_payload(
                if start_step == 0 {
                    caller_input.as_ref()
                } else {
                    None
                },
                traceparent,
            );
            let ingress_node_id = self.schematic.nodes.first().map(|n| n.id.clone());
            // The end of a stream's prefix is not the end of its trace.
            handle.allow_batches(!defer_stream_terminal);
            // No effect starts before its intent is stored, and the entry is
            // stored with the first one.
            let entry_write = if self.schematic.nodes.len() > 1 && finished.is_none() {
                super::JournalWrite::WithNext
            } else {
                super::JournalWrite::Now
            };
            let (confirmation, _) = super::persist_execution_event_with_type(
                handle,
                &trace_id,
                &label,
                &version,
                start_step,
                ingress_node_id,
                "Enter",
                entry_payload,
                crate::PersistenceEventType::Enter,
                entry_write,
            )
            .await;

            if confirmation == crate::execution_report::StoreConfirmation::Unconfirmed {
                if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active.0.block(crate::PersistenceOperation::Intent);
                }
                return Outcome::emit("execution.persistence.intent_unconfirmed", None);
            }

            bus.insert(StartStep(start_step));
            if start_step > 0 {
                bus.insert(ResumptionState {
                    payload: last_payload,
                });
            }
        }

        let should_capture = should_attach_timeline(bus);
        let inserted_timeline = if should_capture {
            ensure_timeline(bus)
        } else {
            false
        };
        let ingress_started = std::time::Instant::now();
        let ingress_enter_ts = now_ms();
        if should_capture
            && let (Some(timeline), Some(ingress)) =
                (bus.read_mut::<Timeline>(), self.schematic.nodes.first())
        {
            timeline.push(TimelineEvent::NodeEnter {
                node_id: ingress.id.clone(),
                node_label: ingress.label.clone(),
                timestamp: ingress_enter_ts,
            });
        }

        let outcome = if let Some(finished) = finished {
            tracing::info!(trace_id = %trace_id, "Every step has a recorded result; recording the end");
            finished
        } else {
            use futures_util::FutureExt as _;
            let fut = (self.executor)(input, resources, bus).instrument(circuit_span.clone());
            match AssertUnwindSafe(fut).catch_unwind().await {
                Ok(outcome) => outcome,
                Err(panic_payload) => {
                    let msg = extract_panic_message(&panic_payload);
                    tracing::error!(
                        ranvier.circuit = %label,
                        panic_message = %msg,
                        "Transition panicked during Axon execution"
                    );
                    // Try to construct Fault(E) via serde deserialization
                    match serde_json::from_value::<E>(serde_json::Value::String(format!(
                        "Transition panicked: {msg}"
                    ))) {
                        Ok(e) => Outcome::Fault(e),
                        Err(_) => {
                            // E cannot deserialize from a string; emit a panic signal instead
                            Outcome::emit(
                                "ranvier.transition.panic",
                                Some(serde_json::json!({
                                    "message": msg,
                                    "circuit": label,
                                })),
                            )
                        }
                    }
                }
            }
        };
        circuit_span.record("ranvier.outcome_kind", outcome_kind_name(&outcome));
        if let Some(target) = outcome_target(&outcome) {
            circuit_span.record("ranvier.outcome_target", tracing::field::display(&target));
        }

        // Automated Saga Rollback (LIFO) is permitted only after the faulting
        // result was confirmed. Unknown result acknowledgements require
        // reconciliation and must not trigger another effect.
        let persistence_failed = bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.has_failure());
        if !persistence_failed
            && matches!(outcome, Outcome::Fault(_))
            && effective_saga_policy == SagaPolicy::Enabled
        {
            self.rollback_saga(resources, bus, &trace_id).await;
        }

        let ingress_exit_ts = now_ms();
        if should_capture
            && let (Some(timeline), Some(ingress)) =
                (bus.read_mut::<Timeline>(), self.schematic.nodes.first())
        {
            timeline.push(TimelineEvent::NodeExit {
                node_id: ingress.id.clone(),
                outcome_type: outcome_type_name(&outcome),
                duration_ms: ingress_started.elapsed().as_millis() as u64,
                timestamp: ingress_exit_ts,
            });
        }

        // A recovery failure raised inside the graph cannot certify terminal
        // history or completion. Preserve earlier history for reconciliation.
        // A failed or uncertain write cannot be followed by terminal history,
        // compensation, or a completion claim. Preserve the domain result for
        // the invocation report and let an operator reconcile the trace.
        if bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.has_failure())
        {
            super::flush_execution_events(persistence_handle.as_ref()).await;
            return outcome;
        }

        // Terminal is a cursor after the entire graph, not an alias for the
        // first post-entry step. This keeps a lost terminal ACK beyond every
        // executable node so a later invocation must reconcile instead of
        // replaying the final transition. External compensation, when
        // configured, must be journaled before this terminal event.
        let fault_step = u64::try_from(self.schematic.nodes.len()).unwrap_or(u64::MAX);
        let mut terminal_step = fault_step;
        let mut terminal_event_confirmed = false;
        let mut completion = completion_from_outcome(&outcome);
        // External compensation reverses the observed business effect even without
        // an execution-trace store; only its trace event and completion are optional.
        if matches!(outcome, Outcome::Fault(_))
            && let Some(compensation) = compensation_handle.as_ref()
            && compensation_auto_trigger(bus)
        {
            let mut context = CompensationContext {
                trace_id: trace_id.clone(),
                circuit: label.clone(),
                fault_kind: outcome_kind_name(&outcome).to_string(),
                fault_step,
                timestamp_ms: now_ms(),
                intent_sequence: None,
            };

            let compensation_step = fault_step.saturating_add(1);
            if persistence_handle.is_some() {
                let intent_payload = serde_json::json!({
                    "kind": "external_compensation",
                    "fault_kind": outcome_kind_name(&outcome),
                    "fault_step": fault_step,
                });
                match super::persist_effect_intent_sequence(
                    &intent_payload,
                    bus,
                    "external-compensation",
                    compensation_step,
                )
                .await
                {
                    Ok(sequence) => context.intent_sequence = sequence,
                    Err(()) => return outcome,
                }
            }

            let journal = external_compensation_journal(bus, &trace_id);
            let compensated = run_compensation(
                compensation,
                context,
                compensation_retry_policy,
                compensation_idempotency.clone(),
                bus.read::<crate::execution_observation::ActiveObservation>()
                    .map(|active| active.0.clone()),
                Some(journal),
            )
            .await;
            if compensated {
                if let Some(handle) = persistence_handle.as_ref() {
                    let compensation_event_confirmed = persist_execution_event(
                        handle,
                        &trace_id,
                        &label,
                        &version,
                        compensation_step,
                        Some("external-compensation".to_string()),
                        "Compensated",
                        Some(serde_json::json!({"outcome": "completed"})),
                    )
                    .await
                        == crate::execution_report::StoreConfirmation::Confirmed;
                    if compensation_event_confirmed {
                        completion = CompletionState::Compensated;
                        terminal_step = compensation_step.saturating_add(1);
                    } else if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active
                            .0
                            .block(crate::PersistenceOperation::CompensationEvent);
                    }
                }
            } else if persistence_handle.is_some()
                && let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
            {
                active.0.block(crate::PersistenceOperation::PendingIntent);
            }
        }

        if bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.is_blocked())
        {
            super::flush_execution_events(persistence_handle.as_ref()).await;
            return outcome;
        }

        // A stream node follows this prefix in the same trace (S2). Its own
        // Intent/Result and the Terminal after it are written by the stream journal.
        let stream_follows = defer_stream_terminal && matches!(outcome, Outcome::Next(_));
        // The completion is part of the terminal write if the store can do that.
        let completes_with_terminal = persistence_auto_complete(bus)
            && !persistence_encoding_failed(bus)
            && persistence_handle
                .as_ref()
                .is_some_and(PersistenceHandle::writes_batches);
        if let Some(handle) = persistence_handle.as_ref().filter(|_| !stream_follows) {
            terminal_event_confirmed = super::persist_encoded_execution_event_as(
                handle,
                &trace_id,
                &label,
                &version,
                terminal_step,
                None, // Outcome-level events might not have a single node_id context here
                outcome_kind_name(&outcome),
                serde_json::to_value(&outcome).map(Some),
                bus,
                if completes_with_terminal {
                    super::JournalWrite::Completing(completion.clone())
                } else {
                    super::JournalWrite::Now
                },
            )
            .await
                == crate::execution_report::StoreConfirmation::Confirmed;
            // Only an outcome that cannot be encoded leaves events behind.
            super::flush_execution_events(Some(handle)).await;
        }

        if let Some(handle) = persistence_handle.as_ref()
            && !completes_with_terminal
            && persistence_auto_complete(bus)
            && terminal_event_confirmed
            && !persistence_encoding_failed(bus)
        {
            persist_completion(handle, &trace_id, completion).await;
        }

        if should_capture {
            maybe_export_timeline(bus, &outcome);
        }
        if inserted_timeline {
            let _ = bus.remove::<Timeline>();
        }

        outcome
    }

    /// One invocation deadline across every Saga rollback entry, including prefix cleanup.
    async fn rollback_saga(&self, resources: &Res, bus: &mut Bus, trace_id: &str) {
        {
            bus.clear_access_policy();
            let active = bus
                .read::<crate::execution_observation::ActiveObservation>()
                .cloned();
            if let Some(active) = active {
                if let Some(deadline) = active.0.begin_cleanup() {
                    let journal = bus
                        .read::<crate::SagaRollbackJournal>()
                        .filter(|journal| journal.matches_trace(trace_id))
                        .cloned()
                        .unwrap_or_else(|| crate::SagaRollbackJournal::new(trace_id));
                    journal.mark_unfinished();
                    bus.insert(journal);
                    bus.set_cancellation_token(CancellationToken::new());
                    // Short-circuit: the bounded rollback runs only when the
                    // deadline has not already passed.
                    if deadline <= tokio::time::Instant::now()
                        || tokio::time::timeout_at(
                            deadline,
                            self.rollback_saga_unbounded(resources, bus, trace_id),
                        )
                        .await
                        .is_err()
                    {
                        active.0.cleanup_expired();
                    }
                    bus.clear_access_policy();
                    return;
                }
            }
        }
        self.rollback_saga_unbounded(resources, bus, trace_id).await;
    }

    async fn rollback_saga_unbounded(&self, resources: &Res, bus: &mut Bus, trace_id: &str) {
        use crate::saga_report::{SagaRollbackJournal, SagaRollbackOutcome};
        let journal = bus
            .read::<SagaRollbackJournal>()
            .filter(|journal| journal.matches_trace(trace_id))
            .cloned()
            .unwrap_or_else(|| SagaRollbackJournal::new(trace_id));
        bus.insert(journal.clone());
        while let Some(task) = {
            let mut stack = bus.read_mut::<SagaStack>();
            stack.as_mut().and_then(|stack| stack.pop())
        } {
            tracing::info!(trace_id = %trace_id, node_id = %task.node_id, "Compensating step: {}", task.node_label);

            // Journal and active hook share one immutable original allocation.
            // Timeout/drop keeps its bytes in custody without cloning snapshots.
            let task = std::sync::Arc::new(task);
            journal.push_task_shared(task.clone());
            let handler = match self.saga_compensation_registry.read() {
                Ok(registry) => registry.get(&task.node_id),
                Err(poisoned) => {
                    tracing::warn!(
                        trace_id = %trace_id,
                        node_id = %task.node_id,
                        "Saga compensation registry lock was poisoned; recovering registry for rollback lookup"
                    );
                    poisoned.into_inner().get(&task.node_id)
                }
            };
            if let Some(handler) = handler {
                let compensation_step = if bus.has::<PersistenceHandle>() {
                    let Some(compensation_step) = bus
                        .read::<ranvier_core::schematic::Schematic>()
                        .and_then(|schematic| {
                            schematic
                                .nodes
                                .iter()
                                .position(|node| node.id == task.node_id)
                        })
                    else {
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active.0.block(crate::PersistenceOperation::Intent);
                        }
                        journal.settle(SagaRollbackOutcome::NotInvoked);
                        bus.insert(journal.clone());
                        break;
                    };
                    let compensation_input =
                        match serde_json::from_slice::<serde_json::Value>(&task.input_snapshot) {
                            Ok(input) => input,
                            Err(_) => {
                                if let Some(active) =
                                    bus.read::<crate::execution_observation::ActiveObservation>()
                                {
                                    active.0.block(crate::PersistenceOperation::RecoveryPayload);
                                }
                                journal.settle(SagaRollbackOutcome::NotInvoked);
                                bus.insert(journal.clone());
                                break;
                            }
                        };
                    if !super::persist_effect_intent(
                        &compensation_input,
                        bus,
                        &task.node_id,
                        compensation_step as u64,
                    )
                    .await
                    {
                        journal.settle(SagaRollbackOutcome::NotInvoked);
                        bus.insert(journal.clone());
                        break;
                    }
                    compensation_step as u64
                } else {
                    0
                };
                if let Some(active) = bus.read::<crate::execution_observation::ActiveObservation>()
                {
                    active.0.effect();
                }
                bus.insert(journal.clone());
                use futures_util::FutureExt as _;
                // Factory invocation can unwind before returning its future.
                let compensation_span = tracing::info_span!(
                    "Node",
                    ranvier.node = %task.node_label,
                    ranvier.compensation = true
                );
                let result =
                    AssertUnwindSafe(async { handler(&task.input_snapshot, resources, bus).await })
                        .catch_unwind()
                        .instrument(compensation_span)
                        .await;
                // A panicked handler bypasses its normal guard removal. Journal
                // writes and the next handler belong to the framework scope.
                bus.clear_access_policy();
                let result = match result {
                    Ok(result) => result,
                    Err(_) => {
                        journal.settle(SagaRollbackOutcome::Panicked);
                        bus.insert(journal.clone());
                        tracing::error!(trace_id = %trace_id, node_id = %task.node_id, "Saga compensation panicked");
                        continue;
                    }
                };
                let outcome = match &result {
                    Outcome::Next(()) => SagaRollbackOutcome::Completed,
                    Outcome::Fault(_) => SagaRollbackOutcome::Fault,
                    Outcome::Emit(_, _) => SagaRollbackOutcome::Emitted,
                    Outcome::Branch(_, _) => SagaRollbackOutcome::Branched,
                    Outcome::Jump(_, _) => SagaRollbackOutcome::Jumped,
                };
                journal.settle(outcome);
                bus.insert(journal.clone());
                if let Some(handle) = bus.read::<PersistenceHandle>() {
                    let trace = persistence_trace_id(bus);
                    let (circuit, version) = bus
                        .read::<ranvier_core::schematic::Schematic>()
                        .map(|schematic| {
                            (
                                schematic.name.clone(),
                                schematic.effective_version().to_owned(),
                            )
                        })
                        .unwrap_or_default();
                    let event_payload = serde_json::json!({
                        "outcome": match outcome {
                            SagaRollbackOutcome::Completed => "completed",
                            SagaRollbackOutcome::Fault => "fault",
                            SagaRollbackOutcome::Emitted => "emitted",
                            SagaRollbackOutcome::Branched => "branched",
                            SagaRollbackOutcome::Jumped => "jumped",
                            SagaRollbackOutcome::Panicked => "panicked",
                            SagaRollbackOutcome::InProgress => "in_progress",
                            SagaRollbackOutcome::NotInvoked => "not_invoked",
                            SagaRollbackOutcome::MissingHandler => "missing_handler",
                        }
                    });
                    let confirmation = persist_execution_event(
                        handle,
                        &trace,
                        &circuit,
                        &version,
                        compensation_step,
                        Some(task.node_id.clone()),
                        "SagaCompensation",
                        Some(event_payload),
                    )
                    .await;
                    if confirmation == crate::execution_report::StoreConfirmation::Unconfirmed {
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active
                                .0
                                .block(crate::PersistenceOperation::CompensationEvent);
                        }
                        break;
                    }
                }
                match result {
                    Outcome::Fault(_) => {
                        tracing::error!(trace_id = %trace_id, node_id = %task.node_id, "Saga compensation returned a fault");
                    }
                    Outcome::Emit(_, _) => {
                        tracing::warn!(trace_id = %trace_id, node_id = %task.node_id, "Saga compensation emitted an incomplete outcome");
                    }
                    _ => {}
                }
            } else {
                journal.settle(SagaRollbackOutcome::MissingHandler);
                tracing::warn!(trace_id = %trace_id, node_id = %task.node_id, "No compensation handler found in registry for saga rollback");
            }
        }
        journal.finish();
        let report = journal.snapshot();
        let complete = report.is_complete();
        bus.insert(journal);
        bus.insert(report);
        tracing::info!(trace_id = %trace_id, complete, "Saga automated rollback finished");
    }

    async fn finish_cancellation(
        &self,
        resources: &Res,
        bus: &mut Bus,
        context: CancellationContext,
        caller_input: Option<serde_json::Value>,
    ) {
        if bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.has_failure())
        {
            // A write/load whose acknowledgement was already lost cannot be
            // followed by an automatic cancellation rewrite or compensator.
            return;
        }
        // A pre-cancelled token can win before execute_domain installs the
        // current graph in the Bus. Cleanup still needs that identity to
        // journal external-compensation Intent/Result events against the same
        // circuit and schema version as the entry marker.
        bus.insert(self.schematic.clone());
        let trace_id = persistence_trace_id(bus);
        let label = self.schematic.name.clone();
        let version = self.schematic.effective_version().to_owned();
        let persistence_handle = bus.read::<PersistenceHandle>().cloned();
        let compensation_handle = bus.read::<CompensationHandle>().cloned();
        let compensation_retry_policy = compensation_retry_policy(bus);
        let compensation_idempotency = bus.read::<CompensationIdempotencyHandle>().cloned();
        // Cleanup starts from the stored trace.
        super::flush_execution_events(persistence_handle.as_ref()).await;
        if bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.has_failure())
        {
            return;
        }
        let effective_saga_policy = self
            .dynamic_saga_policy
            .as_ref()
            .map(|policy| policy.current())
            .unwrap_or_else(|| self.saga_policy.clone());

        let (cancellation_step, persistence_writable) = if let Some(handle) =
            persistence_handle.as_ref()
        {
            let (next_step, needs_entry) = match handle.store().load(&trace_id).await {
                Ok(Some(trace)) => {
                    if let Err(validation) = crate::persistence::validate_persisted_trace(&trace) {
                        let operation = match validation {
                            crate::persistence::TraceValidationError::UnsupportedFormat => {
                                crate::PersistenceOperation::UnsupportedFormat
                            }
                            crate::persistence::TraceValidationError::PendingIntent => {
                                crate::PersistenceOperation::PendingIntent
                            }
                            crate::persistence::TraceValidationError::MissingTerminal => {
                                crate::PersistenceOperation::Terminal
                            }
                        };
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active.0.block(operation);
                        }
                        return;
                    }
                    if has_unusable_recovery_payload(&trace) {
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active.0.block(crate::PersistenceOperation::RecoveryPayload);
                        }
                        return;
                    }
                    if trace.completion.is_some() {
                        tracing::warn!(
                            trace_id = %trace_id,
                            completion = ?trace.completion,
                            "Cancellation cleanup will not overwrite an already completed trace"
                        );
                        return;
                    }
                    // Cleanup of a continued trace belongs to the input that
                    // started it (same rule as execute_domain).
                    if trace.schematic_version == version
                        && !super::ResumeOrigin::of(&trace).accepts(caller_input.as_ref())
                    {
                        if let Some(active) =
                            bus.read::<crate::execution_observation::ActiveObservation>()
                        {
                            active.0.block(crate::PersistenceOperation::ResumeInput);
                        }
                        return;
                    }
                    handle.set_next_event_sequence(u64::try_from(trace.events.len()).unwrap_or(0));
                    (
                        trace
                            .events
                            .last()
                            .map(|event| event.step.saturating_add(1))
                            .unwrap_or(0),
                        false,
                    )
                }
                // Preserve the persistence state-machine invariant that a
                // terminal always follows a confirmed entry marker.
                Ok(None) => {
                    handle.set_next_event_sequence(0);
                    (1, true)
                }
                Err(_) => {
                    tracing::warn!(
                        trace_id = %trace_id,
                        store_operation = "cancellation_load",
                        "Failed to inspect persistence cursor before cancellation"
                    );
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active.0.block(crate::PersistenceOperation::Load);
                    }
                    return;
                }
            };
            if needs_entry {
                let ingress_node_id = self.schematic.nodes.first().map(|node| node.id.clone());
                let confirmation = persist_execution_event(
                    handle,
                    &trace_id,
                    &label,
                    &version,
                    0,
                    ingress_node_id,
                    "Enter",
                    caller_input.as_ref().map(super::enter_input_payload),
                )
                .await;
                if confirmation == crate::execution_report::StoreConfirmation::Unconfirmed {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active.0.block(crate::PersistenceOperation::Intent);
                    }
                    return;
                }
            }
            (next_step, true)
        } else {
            (0, false)
        };

        if effective_saga_policy == SagaPolicy::Enabled {
            self.rollback_saga(resources, bus, &trace_id).await;
        }
        if bus
            .read::<crate::execution_observation::ActiveObservation>()
            .is_some_and(|active| active.0.is_blocked())
        {
            return;
        }

        let mut completion = CompletionState::Cancelled;
        let mut terminal_step = cancellation_step;
        if let Some(compensation) = compensation_handle.as_ref()
            && compensation_auto_trigger(bus)
        {
            let mut compensation_context = CompensationContext {
                trace_id: trace_id.clone(),
                circuit: label.clone(),
                fault_kind: "Cancelled".to_string(),
                fault_step: cancellation_step,
                timestamp_ms: now_ms(),
                intent_sequence: None,
            };

            let compensation_step = cancellation_step.saturating_add(1);
            if persistence_writable {
                let intent_payload = serde_json::json!({
                    "kind": "external_compensation",
                    "fault_kind": "Cancelled",
                    "fault_step": cancellation_step,
                });
                match super::persist_effect_intent_sequence(
                    &intent_payload,
                    bus,
                    "external-compensation",
                    compensation_step,
                )
                .await
                {
                    Ok(sequence) => compensation_context.intent_sequence = sequence,
                    Err(()) => return,
                }
            }

            let journal = external_compensation_journal(bus, &trace_id);
            let compensated = run_compensation(
                compensation,
                compensation_context,
                compensation_retry_policy,
                compensation_idempotency,
                bus.read::<crate::execution_observation::ActiveObservation>()
                    .map(|active| active.0.clone()),
                Some(journal),
            )
            .await;
            if persistence_writable {
                let Some(handle) = persistence_handle.as_ref() else {
                    return;
                };
                if !compensated {
                    // The handler may have partially run. Keep the intent open
                    // so a later invocation cannot replay cleanup automatically.
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active.0.block(crate::PersistenceOperation::PendingIntent);
                    }
                    return;
                }
                let compensation_event_confirmed = persist_execution_event(
                    handle,
                    &trace_id,
                    &label,
                    &version,
                    compensation_step,
                    Some("external-compensation".to_string()),
                    "Compensated",
                    Some(serde_json::json!({"outcome": "completed"})),
                )
                .await
                    == crate::execution_report::StoreConfirmation::Confirmed;
                if !compensation_event_confirmed {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active
                            .0
                            .block(crate::PersistenceOperation::CompensationEvent);
                    }
                    return;
                }
                completion = CompletionState::Compensated;
                terminal_step = compensation_step.saturating_add(1);
            } else if compensated {
                completion = CompletionState::Compensated;
            }
        }

        if let Some(handle) = persistence_handle.as_ref()
            && persistence_writable
        {
            let payload = match serde_json::to_value(&context) {
                Ok(payload) => Some(payload),
                Err(_) => {
                    if let Some(active) =
                        bus.read::<crate::execution_observation::ActiveObservation>()
                    {
                        active
                            .0
                            .encoding_failed(crate::PersistenceOperation::Terminal);
                    }
                    return;
                }
            };
            let terminal_event_confirmed = persist_execution_event(
                handle,
                &trace_id,
                &label,
                &version,
                terminal_step,
                None,
                "Cancelled",
                payload,
            )
            .await
                == crate::execution_report::StoreConfirmation::Confirmed;
            if !terminal_event_confirmed {
                return;
            }
            if persistence_auto_complete(bus)
                && terminal_event_confirmed
                && !persistence_encoding_failed(bus)
            {
                persist_completion(handle, &trace_id, completion).await;
            }
        }
    }
}

/// Convenience methods for Axons with `Res = ()` (no external resources).
impl<In, Out, E> Axon<In, Out, E, ()>
where
    In: Send + Sync + Serialize + DeserializeOwned + 'static,
    Out: Send + Sync + Serialize + DeserializeOwned + 'static,
    E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
{
    /// Execute the Axon without requiring an explicit `&()` resources argument.
    ///
    /// This is a convenience wrapper around [`execute`](Self::execute) for Axons
    /// that do not use external resources (`Res = ()`).
    ///
    /// # Example
    ///
    /// ```rust
    /// use ranvier_core::{bus::Bus, outcome::Outcome};
    /// use ranvier_runtime::{Axon, ExecutionReport};
    /// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
    /// let axon = Axon::<u32, u32, String>::new("identity");
    /// let mut bus = Bus::new();
    /// let outcome = axon.execute_simple(7, &mut bus).await;
    /// assert!(matches!(outcome, ExecutionReport::Unpersisted { result: Outcome::Next(7), .. }));
    /// // Explicit resources give the same result, using a new request bus.
    /// let mut explicit_bus = Bus::new();
    /// let explicit = axon.execute(7, &(), &mut explicit_bus).await;
    /// assert!(matches!(explicit, ExecutionReport::Unpersisted { result: Outcome::Next(7), .. }));
    /// # });
    /// ```
    pub async fn execute_simple(
        &self,
        input: In,
        bus: &mut Bus,
    ) -> crate::ExecutionReport<Outcome<Out, E>> {
        self.execute(input, &(), bus).await
    }

    /// Execute without explicit resources using cooperative cancellation.
    pub async fn execute_simple_cancellable(
        &self,
        input: In,
        bus: &mut Bus,
        token: CancellationToken,
    ) -> crate::ExecutionReport<ExecutionTerminal<Out, E>> {
        self.execute_cancellable(input, &(), bus, token).await
    }
}

#[cfg(all(test, feature = "streaming"))]
mod scoped_stream_tests {
    use super::*;
    use futures_util::StreamExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Resources(AtomicUsize);
    #[derive(Clone)]
    struct Effect;
    #[async_trait::async_trait]
    impl ranvier_core::Transition<(), ()> for Effect {
        type Error = String;
        type Resources = Resources;
        async fn run(&self, _: (), resources: &Resources, _: &mut Bus) -> Outcome<(), String> {
            resources.0.fetch_add(1, Ordering::SeqCst);
            Outcome::Next(())
        }
    }
    #[derive(Clone)]
    struct Init;
    #[async_trait::async_trait]
    impl ranvier_core::streaming::StreamingTransition<()> for Init {
        type Error = String;
        type Resources = Resources;
        type Item = ();
        async fn run_stream(
            &self,
            _: (),
            _: &Resources,
            _: &mut Bus,
        ) -> Result<std::pin::Pin<Box<dyn futures_core::Stream<Item = ()> + Send>>, String>
        {
            Ok(Box::pin(futures_util::stream::empty()))
        }
    }
    #[tokio::test]
    async fn exhausted_cleanup_does_not_reuse_old_finished_journal_for_new_stack() {
        let resources = Resources(AtomicUsize::new(0));
        let graph = Axon::<(), (), String, Resources>::start("expired-again");
        let mut bus = Bus::new();
        let mut owner = crate::execution_observation::InvocationOwner::begin(&mut bus);
        let trace = persistence_trace_id(owner.bus());
        let journal = crate::SagaRollbackJournal::new(&trace);
        journal.finish();
        assert!(journal.snapshot().is_complete());
        owner.bus().insert(journal);
        let mut stack = SagaStack::new();
        stack.push(
            "new-task".into(),
            "private-label".into(),
            b"private-input".to_vec(),
        );
        owner.bus().insert(stack);
        let cleanup = graph
            .cleanup_stream_initialization_with_grace(
                &resources,
                owner.bus(),
                true,
                Some(std::time::Duration::ZERO),
            )
            .await
            .unwrap();
        assert!(!cleanup.finished);
        assert!(!cleanup.is_complete());
        assert!(cleanup.steps.is_empty());
        assert_eq!(
            owner.bus().read::<SagaStack>().unwrap().tasks[0].input_snapshot,
            b"private-input"
        );
        assert_eq!(resources.0.load(Ordering::SeqCst), 0);
    }
    #[tokio::test]
    async fn scoped_child_cleanup_uses_live_registry_without_touching_parent_inputs() {
        let resources = Resources(AtomicUsize::new(0));
        let prefix = Axon::<(), (), String, Resources>::start("scoped-child")
            .with_saga_policy(SagaPolicy::Enabled)
            .then_compensated(Effect, Effect);
        let mut bus = Bus::new();
        let mut parent = crate::execution_observation::InvocationOwner::begin(&mut bus);
        let mut parent_stack = SagaStack::new();
        parent_stack.push(
            "parent-node".into(),
            "private-parent".into(),
            b"private-parent-input".to_vec(),
        );
        parent.bus().insert(parent_stack);
        let parent_trace = persistence_trace_id(parent.bus());
        {
            let mut child = crate::execution_observation::InvocationOwner::begin(parent.bus());
            let child_trace = persistence_trace_id(child.bus());
            assert_ne!(child_trace, parent_trace);
            let report = prefix
                .initialize_stream_in_scope_with_cleanup_grace(
                    (),
                    &resources,
                    &mut child,
                    &Init,
                    None,
                    None,
                    None,
                )
                .await;
            assert!(matches!(
                report,
                crate::StreamInitializationReport::Ready { .. }
            ));
            let stack = child.bus().read::<SagaStack>().unwrap();
            assert_eq!(stack.tasks.len(), 1);
            assert_ne!(stack.tasks[0].node_id, "parent-node");
            let cleanup = prefix
                .cleanup_stream_initialization_with_grace(&resources, child.bus(), true, None)
                .await
                .unwrap();
            assert!(cleanup.is_complete());
            assert_eq!(cleanup.steps.len(), 1);
            assert_eq!(resources.0.load(Ordering::SeqCst), 2);
            assert_eq!(persistence_trace_id(child.bus()), child_trace);
            assert!(child.bus().read::<SagaStack>().unwrap().is_empty());
        }
        assert_eq!(persistence_trace_id(parent.bus()), parent_trace);
        let stack = parent.bus().read::<SagaStack>().unwrap();
        assert_eq!(stack.tasks.len(), 1);
        assert_eq!(stack.tasks[0].node_id, "parent-node");
        assert_eq!(stack.tasks[0].input_snapshot, b"private-parent-input");
    }
    #[tokio::test]
    async fn scoped_ready_keeps_original_invocation_and_pending_tasks_until_owner_drop() {
        let resources = Resources(AtomicUsize::new(0));
        let prefix = Axon::<(), (), String, Resources>::start("scoped-ready")
            .with_saga_policy(SagaPolicy::Enabled)
            .then_compensated(Effect, Effect);
        let mut bus = Bus::new();
        {
            let mut owner = crate::execution_observation::InvocationOwner::begin(&mut bus);
            let trace = persistence_trace_id(owner.bus());
            let report = prefix
                .initialize_stream_in_scope_with_cleanup_grace(
                    (),
                    &resources,
                    &mut owner,
                    &Init,
                    None,
                    None,
                    None,
                )
                .await;
            let crate::StreamInitializationReport::Ready { mut value, .. } = report else {
                panic!("expected Ready");
            };
            assert!(value.source.next().await.is_none());
            assert_eq!(persistence_trace_id(owner.bus()), trace);
            assert_eq!(owner.bus().read::<SagaPolicy>(), Some(&SagaPolicy::Enabled));
            assert_eq!(owner.bus().read::<SagaStack>().unwrap().tasks.len(), 1);
            assert!(crate::execution_observation::has_stream_recovery_authority(
                owner.bus()
            ));
            assert_eq!(resources.0.load(Ordering::SeqCst), 1);
        }
        assert!(!bus.has::<crate::execution_observation::InvocationTrace>());
        assert_eq!(bus.read::<SagaStack>().unwrap().tasks.len(), 1);
    }
}
