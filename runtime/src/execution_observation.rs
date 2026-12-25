use crate::execution_report::{
    CompletionConfirmation, EffectBoundary, ExecutionReport, PersistenceOperation,
};
use crate::persistence::*;
use ranvier_core::Bus;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(crate) struct Observation {
    failure: Mutex<Option<PersistenceOperation>>,
    effect: AtomicBool,
    attempted_write: AtomicBool,
    completed: AtomicBool,
    blocked: AtomicBool,
    unconfirmed_result_write: AtomicBool,
    encoding_failed: AtomicBool,
    /// Label of the latest effectful node; names the node in the
    /// `ranvier.effect.unconfirmed` metric event.
    effect_node: Mutex<Option<String>>,
    cleanup_budget: Mutex<Option<CleanupWindow>>,
    #[cfg(feature = "streaming")]
    cleanup_observer:
        Mutex<Option<tokio::sync::watch::Sender<crate::streaming_recovery::SupervisorObservation>>>,
}

struct CleanupWindow {
    grace: std::time::Duration,
    deadline: Option<tokio::time::Instant>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saga_report::tests::JournalTestExt as _;
    use futures_util::FutureExt;

    #[cfg(feature = "streaming")]
    #[test]
    fn cleanup_budget_is_sticky_and_child_invocation_does_not_replace_parent_budget() {
        let mut bus = Bus::new();
        let mut parent = InvocationOwner::begin(&mut bus);
        let active = parent.bus().read::<ActiveObservation>().unwrap().0.clone();
        active.configure_cleanup(std::time::Duration::ZERO);
        let original = active.begin_cleanup().unwrap();
        active.configure_cleanup(std::time::Duration::from_secs(60));
        assert_eq!(active.begin_cleanup(), Some(original));
        {
            let mut child = InvocationOwner::begin(parent.bus());
            let child_active = child.bus().read::<ActiveObservation>().unwrap().0.clone();
            assert!(child_active.begin_cleanup().is_none());
            child_active.configure_cleanup(std::time::Duration::from_secs(30));
            assert!(child_active.begin_cleanup().unwrap() > original);
        }
        let restored = parent.bus().read::<ActiveObservation>().unwrap().0.clone();
        assert!(Arc::ptr_eq(&active, &restored));
        assert_eq!(restored.begin_cleanup(), Some(original));
    }
    struct TestDlqSink;
    #[async_trait::async_trait]
    impl ranvier_core::event::DlqSink for TestDlqSink {
        async fn store_dead_letter(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
            _: &[u8],
        ) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn nested_token_restores_exact_storage_on_finish_or_drop() {
        use ranvier_core::iam::IamToken;
        for mode in 0..5 {
            for finish in [false, true] {
                let mut root = Bus::new();
                if mode == 1 {
                    root.insert(IamToken("parent-fixture-token".into()));
                }
                if mode >= 2 {
                    root.insert_shared(IamToken("parent-fixture-token".into()));
                }
                let mut fork = if mode >= 3 {
                    Some(root.fork_for_parallel())
                } else {
                    None
                };
                let bus = if mode == 4 {
                    fork.as_mut().unwrap()
                } else {
                    &mut root
                };
                let mut parent = InvocationOwner::begin(bus);
                let ptr = parent
                    .bus()
                    .read::<IamToken>()
                    .map(|v| v as *const IamToken);
                {
                    let mut child = InvocationOwner::begin(parent.bus());
                    if mode >= 3 {
                        assert!(child.bus().remove::<IamToken>().is_none());
                    }
                    child
                        .bus()
                        .insert_shared(IamToken("child-fixture-token".into()));
                    if finish {
                        let _ = child.finish(());
                    }
                }
                assert_eq!(
                    parent
                        .bus()
                        .read::<IamToken>()
                        .map(|v| v as *const IamToken),
                    ptr
                );
                assert_eq!(
                    parent.bus().read::<IamToken>().map(|v| v.0.as_str()),
                    if mode == 0 {
                        None
                    } else {
                        Some("parent-fixture-token")
                    }
                );
                assert_eq!(
                    parent
                        .bus()
                        .fork_for_parallel()
                        .read::<IamToken>()
                        .is_some(),
                    mode >= 2
                );
                drop(parent);
                if mode >= 3 {
                    assert_eq!(root.read::<IamToken>().unwrap().0, "parent-fixture-token");
                    assert_eq!(
                        fork.as_ref().unwrap().read::<IamToken>().unwrap().0,
                        "parent-fixture-token"
                    );
                }
            }
        }
    }

    #[test]
    fn nested_identity_restores_presence_storage_and_absence_after_finish_or_drop() {
        use ranvier_core::iam::IamIdentity;
        for present in [false, true] {
            for shared in [false, true] {
                for finish in [false, true] {
                    let mut bus = Bus::new();
                    let mut parent = InvocationOwner::begin(&mut bus);
                    if present {
                        let identity = IamIdentity::new("parent").with_role("parent");
                        if shared {
                            parent.bus().insert_shared(identity);
                        } else {
                            parent.bus().insert(identity);
                        }
                    }
                    let ptr = parent
                        .bus()
                        .read::<IamIdentity>()
                        .map(|v| v as *const IamIdentity);
                    {
                        let mut child = InvocationOwner::begin(parent.bus());
                        child.bus().insert_shared(IamIdentity::new("child"));
                        if finish {
                            let _ = child.finish(());
                        }
                    }
                    assert_eq!(
                        parent
                            .bus()
                            .read::<IamIdentity>()
                            .map(|v| v as *const IamIdentity),
                        ptr
                    );
                    assert_eq!(
                        parent
                            .bus()
                            .read::<IamIdentity>()
                            .map(|v| v.subject.as_str()),
                        if present { Some("parent") } else { None }
                    );
                    assert_eq!(
                        parent
                            .bus()
                            .fork_for_parallel()
                            .read::<IamIdentity>()
                            .is_some(),
                        present && shared
                    );
                }
            }
        }
    }

    #[test]
    fn nested_config_restores_values_and_absence_after_finish_or_drop() {
        use ranvier_core::{
            event::{DlqPolicy, DlqSink},
            saga::SagaPolicy,
            schematic::Schematic,
        };
        for configured in [false, true] {
            for finish in [false, true] {
                let mut bus = Bus::new();
                let mut parent = InvocationOwner::begin(&mut bus);
                let parent_sink: Arc<dyn DlqSink> = Arc::new(TestDlqSink);
                if configured {
                    parent.bus().insert(DlqPolicy::SendToDlq);
                    parent.bus().insert(SagaPolicy::Disabled);
                    parent
                        .bus()
                        .insert(crate::Axon::<i32, i32, String>::start("parent").into_schematic());
                    parent.bus().insert(parent_sink.clone());
                }
                {
                    let mut child = InvocationOwner::begin(parent.bus());
                    child.bus().insert(DlqPolicy::Drop);
                    child.bus().insert(SagaPolicy::Enabled);
                    child
                        .bus()
                        .insert(crate::Axon::<i32, i32, String>::start("child").into_schematic());
                    child
                        .bus()
                        .insert::<Arc<dyn DlqSink>>(Arc::new(TestDlqSink));
                    if finish {
                        let _ = child.finish(());
                    }
                }
                if configured {
                    assert_eq!(
                        parent.bus().read::<DlqPolicy>(),
                        Some(&DlqPolicy::SendToDlq)
                    );
                    assert_eq!(
                        parent.bus().read::<SagaPolicy>(),
                        Some(&SagaPolicy::Disabled)
                    );
                    assert_eq!(parent.bus().read::<Schematic>().unwrap().name, "parent");
                    assert!(Arc::ptr_eq(
                        parent.bus().read::<Arc<dyn DlqSink>>().unwrap(),
                        &parent_sink
                    ));
                } else {
                    assert!(parent.bus().read::<DlqPolicy>().is_none());
                    assert!(parent.bus().read::<SagaPolicy>().is_none());
                    assert!(parent.bus().read::<Schematic>().is_none());
                    assert!(parent.bus().read::<Arc<dyn DlqSink>>().is_none());
                }
            }
        }
    }

    #[test]
    fn invocation_restores_caller_access_guard_after_finish_or_drop() {
        use ranvier_core::{BusAccessError, BusAccessPolicy, BusTypeRef};
        for finish in [false, true] {
            let mut bus = Bus::new();
            bus.insert("private".to_string());
            bus.set_access_policy(
                "caller",
                Some(BusAccessPolicy::deny_only(vec![BusTypeRef::of::<String>()])),
            );
            {
                let mut owner = InvocationOwner::begin(&mut bus);
                assert!(owner.bus().get::<String>().is_ok());
                owner
                    .bus()
                    .set_access_policy("child", Some(BusAccessPolicy::allow_only(vec![])));
                if finish {
                    let _ = owner.finish(());
                }
            }
            assert!(
                matches!(bus.get::<String>(), Err(BusAccessError::Unauthorized { transition, .. }) if transition == "caller")
            );
            bus.clear_access_policy();
            assert!(bus.get::<String>().is_ok());
        }
    }

    #[test]
    fn owner_restores_caller_jump_and_removes_invocation_jump() {
        for finish in [false, true] {
            let mut bus = Bus::new();
            {
                let mut owner = InvocationOwner::begin(&mut bus);
                owner.bus().insert(crate::axon::ManualJump {
                    target_node: "generated".into(),
                    payload_override: Some(serde_json::json!(9)),
                });
                if finish {
                    let _ = owner.finish(());
                }
            }
            assert!(bus.read::<crate::axon::ManualJump>().is_none());
            bus.insert(crate::axon::ManualJump {
                target_node: "caller".into(),
                payload_override: Some(serde_json::json!(7)),
            });
            {
                let mut owner = InvocationOwner::begin(&mut bus);
                assert_eq!(
                    owner
                        .bus()
                        .read::<crate::axon::ManualJump>()
                        .unwrap()
                        .target_node,
                    "caller"
                );
                owner.bus().insert(crate::axon::ManualJump {
                    target_node: "replacement".into(),
                    payload_override: None,
                });
                {
                    let mut child = InvocationOwner::begin(owner.bus());
                    child.bus().insert(crate::axon::ManualJump {
                        target_node: "child".into(),
                        payload_override: Some(serde_json::json!(11)),
                    });
                    if finish {
                        let _ = child.finish(());
                    }
                }
                assert_eq!(
                    owner
                        .bus()
                        .read::<crate::axon::ManualJump>()
                        .unwrap()
                        .target_node,
                    "replacement"
                );
                if finish {
                    let _ = owner.finish(());
                }
            }
            let restored = bus.read::<crate::axon::ManualJump>().unwrap();
            assert_eq!(restored.target_node, "caller");
            assert_eq!(restored.payload_override, Some(serde_json::json!(7)));
            let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut owner = InvocationOwner::begin(&mut bus);
                owner.bus().insert(crate::axon::ManualJump {
                    target_node: "panicking".into(),
                    payload_override: None,
                });
                panic!("injected invocation unwind");
            }));
            assert!(unwind.is_err());
            let restored = bus.read::<crate::axon::ManualJump>().unwrap();
            assert_eq!(restored.target_node, "caller");
            assert_eq!(restored.payload_override, Some(serde_json::json!(7)));
        }
    }

    #[test]
    fn owner_restores_parent_checkpoint_position_and_removes_child_position() {
        let mut bus = Bus::new();
        {
            let mut parent = InvocationOwner::begin(&mut bus);
            parent.bus().insert(crate::axon::StartStep(7));
            parent.bus().insert(crate::axon::ResumptionState {
                payload: Some(serde_json::json!({"parent":7})),
            });
            {
                let mut child = InvocationOwner::begin(parent.bus());
                assert!(child.bus().read::<crate::axon::StartStep>().is_none());
                child.bus().insert(crate::axon::StartStep(9));
                assert!(child.bus().read::<crate::axon::ResumptionState>().is_none());
                child.bus().insert(crate::axon::ResumptionState {
                    payload: Some(serde_json::json!({"child":9})),
                });
            }
            assert_eq!(parent.bus().read::<crate::axon::StartStep>().unwrap().0, 7);
            let mut child = InvocationOwner::begin(parent.bus());
            child.bus().insert(crate::axon::ResumptionState {
                payload: Some(serde_json::json!({"finished_child":11})),
            });
            let _ = child.finish(());
            assert_eq!(
                parent
                    .bus()
                    .read::<crate::axon::ResumptionState>()
                    .unwrap()
                    .payload,
                Some(serde_json::json!({"parent":7}))
            );
        }
        assert!(bus.read::<crate::axon::StartStep>().is_none());
        assert!(bus.read::<crate::axon::ResumptionState>().is_none());
    }

    #[test]
    fn dropped_owner_removes_generated_timeline_and_preserves_caller_timeline() {
        let mut bus = Bus::new();
        {
            let mut owner = InvocationOwner::begin(&mut bus);
            owner.bus().insert(ranvier_core::timeline::Timeline::new());
            {
                let _child = InvocationOwner::begin(owner.bus());
            }
            assert!(
                owner
                    .bus()
                    .read::<ranvier_core::timeline::Timeline>()
                    .is_some()
            );
        }
        assert!(bus.read::<ranvier_core::timeline::Timeline>().is_none());
        bus.insert(ranvier_core::timeline::Timeline::new());
        {
            let _owner = InvocationOwner::begin(&mut bus);
        }
        assert!(bus.read::<ranvier_core::timeline::Timeline>().is_some());
    }

    #[test]
    fn invocation_owner_restores_caller_state_during_unwind() {
        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_store(
            InMemoryPersistenceStore::new(),
        ));
        let original = bus.read::<PersistenceHandle>().unwrap().store();
        bus.insert(CompensationIdempotencyHandle::from_store(
            InMemoryCompensationIdempotencyStore::new(),
        ));
        let original_compensation = bus.read::<CompensationIdempotencyHandle>().unwrap().store();
        let parent = ranvier_core::cancellation::CancellationToken::new();
        bus.set_cancellation_token(parent.clone());
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut owner = InvocationOwner::begin(&mut bus);
            owner
                .bus()
                .set_cancellation_token(ranvier_core::cancellation::CancellationToken::new());
            assert!(owner.bus().read::<InvocationTrace>().is_some());
            panic!("injected invocation unwind");
        }));
        assert!(unwind.is_err());
        assert!(Arc::ptr_eq(
            &original,
            &bus.read::<PersistenceHandle>().unwrap().store()
        ));
        assert!(bus.read::<InvocationTrace>().is_none());
        assert!(bus.read::<ActiveObservation>().is_none());
        assert!(Arc::ptr_eq(
            &original_compensation,
            &bus.read::<CompensationIdempotencyHandle>().unwrap().store()
        ));
        parent.cancel(ranvier_core::cancellation::CancellationReason::Explicit);
        assert!(bus.cancellation_token().unwrap().is_cancelled());
    }

    #[test]
    fn dropped_child_owner_restores_parent_invocation() {
        let mut bus = Bus::new();
        bus.insert(PersistenceHandle::from_store(
            InMemoryPersistenceStore::new(),
        ));
        let original = bus.read::<PersistenceHandle>().unwrap().store();
        let mut parent = InvocationOwner::begin(&mut bus);
        let parent_trace = parent.bus().read::<InvocationTrace>().unwrap().0.clone();
        let parent_observation = parent.bus().read::<ActiveObservation>().unwrap().0.clone();
        {
            let mut child = InvocationOwner::begin(parent.bus());
            child.bus().read::<ActiveObservation>().unwrap().0.effect();
            assert_ne!(
                child.bus().read::<InvocationTrace>().unwrap().0,
                parent_trace
            );
        }
        assert_eq!(
            parent.bus().read::<InvocationTrace>().unwrap().0,
            parent_trace
        );
        assert!(!parent_observation.effect.load(Ordering::SeqCst));
        assert!(Arc::ptr_eq(
            &parent_observation,
            &parent.bus().read::<ActiveObservation>().unwrap().0
        ));
        let _ = parent.finish("parent result");
        assert!(Arc::ptr_eq(
            &original,
            &bus.read::<PersistenceHandle>().unwrap().store()
        ));
        assert!(bus.read::<InvocationTrace>().is_none());
        assert!(bus.read::<ActiveObservation>().is_none());
    }

    struct AppliedWithoutAck {
        backing: InMemoryCompensationIdempotencyStore,
        pending: bool,
    }
    #[async_trait::async_trait]
    impl CompensationIdempotencyStore for AppliedWithoutAck {
        async fn was_compensated(&self, key: &str) -> anyhow::Result<bool> {
            self.backing.was_compensated(key).await
        }
        async fn mark_compensated(&self, key: &str) -> anyhow::Result<()> {
            self.backing.mark_compensated(key).await?;
            if self.pending {
                std::future::pending::<()>().await;
            }
            Err(anyhow::anyhow!("private-error-sentinel"))
        }
    }

    async fn check_applied_write(pending: bool) {
        let backing = InMemoryCompensationIdempotencyStore::new();
        let mut bus = Bus::new();
        bus.insert(CompensationIdempotencyHandle::from_store(
            AppliedWithoutAck {
                backing: backing.clone(),
                pending,
            },
        ));
        let original = bus.read::<CompensationIdempotencyHandle>().unwrap().store();
        let session = Session::begin(&mut bus);
        session.observation.effect();
        let store = bus.read::<CompensationIdempotencyHandle>().unwrap().store();
        assert!(!store.was_compensated("key").await.unwrap());
        if pending {
            // Poll through the applied write once, then drop before any ACK.
            assert!(store.mark_compensated("key").now_or_never().is_none());
        } else {
            assert!(store.mark_compensated("key").await.is_err());
        }
        let report = session.finish(&mut bus, "domain-result");
        assert_eq!(
            report,
            ExecutionReport::Unconfirmed {
                result: "domain-result",
                operation: PersistenceOperation::CompensationWrite,
                effect: EffectBoundary::MayHaveRun,
                cleanup: None,
            }
        );
        assert!(backing.was_compensated("key").await.unwrap());
        let restored = bus.read::<CompensationIdempotencyHandle>().unwrap();
        assert!(Arc::ptr_eq(&restored.store(), &original));
        assert!(restored.store().was_compensated("key").await.unwrap());
        assert!(
            !serde_json::to_string(&report)
                .unwrap()
                .contains("private-error-sentinel")
        );
    }

    #[test]
    fn nested_session_restores_parent_cleanup_journal() {
        use crate::saga_report::{SagaRollbackJournal, SagaRollbackOutcome, SagaRollbackReport};
        let mut bus = Bus::new();
        let outer = Session::begin(&mut bus);
        let parent = SagaRollbackJournal::new("parent");
        parent.push("parent-node".into(), SagaRollbackOutcome::InProgress);
        bus.insert(parent.clone());
        let parent_snapshot = parent.snapshot();
        bus.insert(parent_snapshot.clone());
        let inner = Session::begin(&mut bus);
        assert!(bus.read::<SagaRollbackJournal>().is_none());
        let child = SagaRollbackJournal::new("child");
        child.push("child-node".into(), SagaRollbackOutcome::Fault);
        child.finish();
        bus.insert(child.snapshot());
        bus.insert(child);
        let inner_result = inner.finish(&mut bus, "child-result");
        let child_cleanup = inner_result.cleanup().unwrap();
        assert_eq!(child_cleanup.trace_id, "child");
        assert_eq!(child_cleanup.steps[0].outcome, SagaRollbackOutcome::Fault);
        assert!(!child_cleanup.is_complete());
        assert_eq!(bus.read::<SagaRollbackReport>().unwrap(), &parent_snapshot);
        parent.settle(SagaRollbackOutcome::Completed);
        assert_eq!(
            bus.read::<SagaRollbackJournal>().unwrap().snapshot(),
            parent.snapshot()
        );
        assert_eq!(
            bus.read::<SagaRollbackJournal>()
                .unwrap()
                .snapshot()
                .trace_id,
            "parent"
        );
        let outer_result = outer.finish(&mut bus, "parent-result");
        assert_eq!(outer_result.cleanup().unwrap().trace_id, "parent");
        assert_eq!(inner_result.cleanup().unwrap().trace_id, "child");
    }

    #[tokio::test]
    async fn applied_compensation_write_error_preserves_readback_and_report() {
        check_applied_write(false).await;
    }

    #[tokio::test]
    async fn dropped_compensation_write_preserves_readback_and_report() {
        check_applied_write(true).await;
    }
}

impl Observation {
    pub(crate) fn configure_cleanup(&self, grace: std::time::Duration) {
        self.cleanup_budget
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_or_insert(CleanupWindow {
                grace,
                deadline: None,
            });
    }
    #[cfg(feature = "streaming")]
    pub(crate) fn observe_cleanup(
        &self,
        sender: tokio::sync::watch::Sender<crate::streaming_recovery::SupervisorObservation>,
    ) {
        *self
            .cleanup_observer
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(sender);
    }
    pub(crate) fn begin_cleanup(&self) -> Option<tokio::time::Instant> {
        let deadline = {
            let mut budget = self
                .cleanup_budget
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            budget.as_mut().map(|budget| {
                *budget.deadline.get_or_insert_with(|| {
                    let now = tokio::time::Instant::now();
                    now.checked_add(budget.grace).unwrap_or(now)
                })
            })
        };
        #[cfg(feature = "streaming")]
        if deadline.is_some() {
            if let Some(sender) = self
                .cleanup_observer
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
            {
                sender.send_modify(|state| {
                    state.phase = crate::streaming_recovery::SupervisorPhase::CleaningUp
                });
            }
        }
        deadline
    }
    pub(crate) fn cleanup_expired(&self) {
        #[cfg(feature = "streaming")]
        if let Some(sender) = self
            .cleanup_observer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            sender.send_modify(|state| state.cleanup_timed_out = true);
        }
    }

    pub(crate) fn encoding_failed(&self, operation: PersistenceOperation) {
        self.encoding_failed.store(true, Ordering::SeqCst);
        self.failed(operation);
        if matches!(operation, PersistenceOperation::Result) {
            self.unconfirmed_result_write.store(true, Ordering::SeqCst);
        }
    }
    pub(crate) fn has_encoding_failure(&self) -> bool {
        self.encoding_failed.load(Ordering::SeqCst)
    }
    fn failed(&self, operation: PersistenceOperation) {
        let mut failure = self
            .failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if failure.is_none() {
            *failure = Some(operation);
        }
    }
    fn observe<T>(&self, operation: PersistenceOperation, result: &anyhow::Result<T>) {
        if result.is_err() {
            self.failed_store_operation(operation);
        }
    }
    fn failed_store_operation(&self, operation: PersistenceOperation) {
        self.failed(operation);
        if matches!(operation, PersistenceOperation::Result) {
            self.unconfirmed_result_write.store(true, Ordering::SeqCst);
        }
    }
    pub(crate) fn effect(&self) {
        self.effect.store(true, Ordering::SeqCst);
    }
    /// Like [`Self::effect`], and remembers which node ran the effect.
    pub(crate) fn effect_at(&self, node: &str) {
        self.effect();
        *self
            .effect_node
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(node.to_owned());
    }
    fn effect_node(&self) -> Option<String> {
        self.effect_node
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
    /// An effect whose intent was acknowledged stopped before its result
    /// write started: the effect may have run and its result is unrecorded.
    pub(crate) fn effect_interrupted(&self) {
        self.failed_store_operation(PersistenceOperation::Result);
    }
    pub(crate) fn block(&self, operation: PersistenceOperation) {
        self.failed(operation);
        self.blocked.store(true, Ordering::SeqCst);
    }
    pub(crate) fn is_blocked(&self) -> bool {
        self.blocked.load(Ordering::SeqCst)
    }
    pub(crate) fn has_failure(&self) -> bool {
        self.failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }
    pub(crate) fn has_unconfirmed_result_write(&self) -> bool {
        self.unconfirmed_result_write.load(Ordering::SeqCst)
    }
    fn report<T>(&self, result: T, trace_store_configured: bool) -> ExecutionReport<T> {
        let operation = *self
            .failure
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(operation) = operation {
            if self.blocked.load(Ordering::SeqCst) {
                if self.effect.load(Ordering::SeqCst) {
                    return ExecutionReport::Unconfirmed {
                        result,
                        operation,
                        effect: EffectBoundary::MayHaveRun,
                        cleanup: None,
                    };
                }
                return ExecutionReport::BlockedBeforeEffect {
                    operation,
                    effect: EffectBoundary::NotInvoked,
                    cleanup: None,
                };
            }
            return ExecutionReport::Unconfirmed {
                result,
                operation,
                effect: if self.effect.load(Ordering::SeqCst) {
                    EffectBoundary::MayHaveRun
                } else {
                    EffectBoundary::NotInvoked
                },
                cleanup: None,
            };
        }
        if !trace_store_configured {
            return ExecutionReport::Unpersisted {
                result,
                cleanup: None,
            };
        }
        if !self.attempted_write.load(Ordering::SeqCst) {
            return ExecutionReport::NotRequested {
                result,
                cleanup: None,
            };
        }
        ExecutionReport::Recorded {
            result,
            completion: if self.completed.load(Ordering::SeqCst) {
                CompletionConfirmation::Confirmed
            } else {
                CompletionConfirmation::NotRequested
            },
            cleanup: None,
        }
    }
}

// Dropping a polled store future cannot establish non-commit or acknowledgement.
struct ObservedCall<'a> {
    observation: &'a Observation,
    operation: PersistenceOperation,
    settled: bool,
}
impl<'a> ObservedCall<'a> {
    fn new(observation: &'a Observation, operation: PersistenceOperation) -> Self {
        Self {
            observation,
            operation,
            settled: false,
        }
    }
    fn finish<T>(mut self, result: &anyhow::Result<T>) {
        self.observation.observe(self.operation, result);
        self.settled = true;
    }
}
impl Drop for ObservedCall<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.observation.failed_store_operation(self.operation);
            if matches!(self.operation, PersistenceOperation::Intent) {
                self.observation.block(PersistenceOperation::Intent);
            }
        }
    }
}

fn event_operation(event_type: crate::PersistenceEventType) -> PersistenceOperation {
    match event_type {
        crate::PersistenceEventType::Enter => PersistenceOperation::Intent,
        crate::PersistenceEventType::Intent => PersistenceOperation::Intent,
        crate::PersistenceEventType::Result => PersistenceOperation::Result,
        crate::PersistenceEventType::Checkpoint => PersistenceOperation::Result,
        crate::PersistenceEventType::Terminal => PersistenceOperation::Terminal,
        crate::PersistenceEventType::Compensation => PersistenceOperation::CompensationEvent,
    }
}

pub(crate) struct ObservedStore {
    pub(crate) inner: Arc<dyn PersistenceStore>,
    pub(crate) observation: Arc<Observation>,
}
#[async_trait::async_trait]
impl PersistenceStore for ObservedStore {
    async fn append(&self, envelope: PersistenceEnvelope) -> anyhow::Result<()> {
        self.observation
            .attempted_write
            .store(true, Ordering::SeqCst);
        let call = ObservedCall::new(&self.observation, event_operation(envelope.event_type));
        let result = self.inner.append(envelope).await;
        call.finish(&result);
        result
    }
    fn supports_append_batch(&self) -> bool {
        self.inner.supports_append_batch()
    }
    /// One write with one acknowledgement: when it is missing, none of the
    /// events is confirmed and the first one names the failed operation.
    async fn append_batch(
        &self,
        events: Vec<PersistenceEnvelope>,
        completion: Option<CompletionState>,
    ) -> anyhow::Result<()> {
        self.observation
            .attempted_write
            .store(true, Ordering::SeqCst);
        let operation = events
            .first()
            .map_or(PersistenceOperation::Complete, |event| {
                event_operation(event.event_type)
            });
        let completes = completion.is_some();
        let call = ObservedCall::new(&self.observation, operation);
        let result = self.inner.append_batch(events, completion).await;
        call.finish(&result);
        if completes && result.is_ok() {
            self.observation.completed.store(true, Ordering::SeqCst);
        }
        result
    }
    async fn load(&self, trace: &str) -> anyhow::Result<Option<PersistedTrace>> {
        let call = ObservedCall::new(&self.observation, PersistenceOperation::Load);
        let result = self.inner.load(trace).await;
        call.finish(&result);
        result
    }
    async fn resume(&self, trace: &str, step: u64) -> anyhow::Result<ResumeCursor> {
        let call = ObservedCall::new(&self.observation, PersistenceOperation::Load);
        let result = self.inner.resume(trace, step).await;
        call.finish(&result);
        result
    }
    async fn complete(&self, trace: &str, completion: CompletionState) -> anyhow::Result<()> {
        self.observation
            .attempted_write
            .store(true, Ordering::SeqCst);
        let call = ObservedCall::new(&self.observation, PersistenceOperation::Complete);
        let result = self.inner.complete(trace, completion).await;
        call.finish(&result);
        if result.is_ok() {
            self.observation.completed.store(true, Ordering::SeqCst);
        }
        result
    }
    async fn save_intervention(
        &self,
        trace: &str,
        intervention: Intervention,
    ) -> anyhow::Result<()> {
        self.observation
            .attempted_write
            .store(true, Ordering::SeqCst);
        let call = ObservedCall::new(&self.observation, PersistenceOperation::Result);
        let result = self.inner.save_intervention(trace, intervention).await;
        call.finish(&result);
        result
    }
    /// A read for operators, not part of the execution: it does not change
    /// the execution's durability report. Forwarded so a wrapped store does
    /// not silently report "unsupported".
    async fn list_open(&self, query: OpenTraceQuery) -> anyhow::Result<OpenTracePage> {
        self.inner.list_open(query).await
    }
}

#[derive(Clone)]
pub(crate) struct ActiveObservation(pub(crate) Arc<Observation>);

pub(crate) struct ObservedCompensationStore {
    pub(crate) inner: Arc<dyn CompensationIdempotencyStore>,
    pub(crate) observation: Arc<Observation>,
}
#[async_trait::async_trait]
impl CompensationIdempotencyStore for ObservedCompensationStore {
    async fn was_compensated(&self, key: &str) -> anyhow::Result<bool> {
        let call = ObservedCall::new(&self.observation, PersistenceOperation::CompensationRead);
        let result = self.inner.was_compensated(key).await;
        call.finish(&result);
        result
    }
    async fn mark_compensated(&self, key: &str) -> anyhow::Result<()> {
        let call = ObservedCall::new(&self.observation, PersistenceOperation::CompensationWrite);
        let result = self.inner.mark_compensated(key).await;
        call.finish(&result);
        result
    }
}

#[derive(Clone)]
pub(crate) struct InvocationTrace(pub(crate) String);

#[cfg(test)]
mod invocation_trace_tests {
    use super::{InvocationTrace, Session};
    use ranvier_core::Bus;

    #[test]
    fn invocation_identity_is_stable_unique_and_restored_after_nested_finish() {
        let mut bus = Bus::new();
        let parent = Session::begin(&mut bus);
        let parent_id = bus.read::<InvocationTrace>().unwrap().0.clone();
        assert_eq!(bus.read::<InvocationTrace>().unwrap().0, parent_id);
        let child = Session::begin(&mut bus);
        let child_id = bus.read::<InvocationTrace>().unwrap().0.clone();
        assert_ne!(parent_id, child_id);
        let _ = child.finish(&mut bus, ());
        assert_eq!(bus.read::<InvocationTrace>().unwrap().0, parent_id);
        let _ = parent.finish(&mut bus, ());
        assert!(bus.read::<InvocationTrace>().is_none());
        let next = Session::begin(&mut bus);
        assert_ne!(bus.read::<InvocationTrace>().unwrap().0, parent_id);
        let _ = next.finish(&mut bus, ());
        assert!(bus.read::<InvocationTrace>().is_none());
    }
}

/// Private same-Bus invocation marker. Local storage prevents propagation to
/// parallel forks, whose inherited resources keep their own alias constraints.
#[derive(Clone)]
struct ActiveIamBoundary;

/// Owns nested IAM slots independently of persistence observation/report state.
struct IamScope {
    identity: Option<ranvier_core::bus::BusResourceScope>,
    token: Option<ranvier_core::bus::BusResourceScope>,
    marker: ranvier_core::bus::BusResourceScope,
}
impl IamScope {
    fn begin(bus: &mut Bus) -> Self {
        let nested = bus.has::<ActiveIamBoundary>() || bus.has::<ActiveObservation>();
        let identity = nested.then(|| bus.begin_resource_scope::<ranvier_core::iam::IamIdentity>());
        let token = nested.then(|| bus.begin_resource_scope::<ranvier_core::iam::IamToken>());
        let marker = bus.begin_resource_scope::<ActiveIamBoundary>();
        bus.insert(ActiveIamBoundary);
        Self {
            identity,
            token,
            marker,
        }
    }
    fn restore(self, bus: &mut Bus) {
        bus.restore_resource_scope(self.marker);
        if let Some(scope) = self.token {
            bus.restore_resource_scope(scope);
        }
        if let Some(scope) = self.identity {
            bus.restore_resource_scope(scope);
        }
    }
}

/// Preserve nested configuration and the parent Saga task stack.
/// Each child owns independent rollback tasks; root recovery state stays untouched.
struct ConfigurationScope(Vec<ranvier_core::bus::BusResourceScope>);
impl ConfigurationScope {
    fn begin(bus: &mut Bus) -> Self {
        let scope = Self(vec![
            bus.begin_resource_scope::<ranvier_core::event::DlqPolicy>(),
            bus.begin_resource_scope::<Arc<dyn ranvier_core::event::DlqSink>>(),
            bus.begin_resource_scope::<ranvier_core::schematic::Schematic>(),
            bus.begin_resource_scope::<ranvier_core::saga::SagaPolicy>(),
            bus.begin_resource_scope::<ranvier_core::saga::SagaStack>(),
        ]);
        if bus.has::<ranvier_core::saga::SagaStack>() {
            // A clone of the parent's tasks is not a valid child rollback stack.
            // Shadow inherited/aliased storage without mutating its owner.
            bus.insert(ranvier_core::saga::SagaStack::new());
        }
        scope
    }
    fn restore(mut self, bus: &mut Bus) {
        while let Some(scope) = self.0.pop() {
            bus.restore_resource_scope(scope);
        }
    }
}

pub(crate) struct Session {
    original: Option<PersistenceHandle>,
    original_compensation: Option<CompensationIdempotencyHandle>,
    previous: Option<ActiveObservation>,
    nested: bool,
    previous_trace: Option<InvocationTrace>,
    iam_scope: IamScope,
    config_scope: Option<ConfigurationScope>,
    previous_cleanup: Option<crate::saga_report::SagaRollbackJournal>,
    previous_cleanup_report: Option<crate::saga_report::SagaRollbackReport>,
    observation: Arc<Observation>,
}
impl Session {
    pub(crate) fn begin(bus: &mut Bus) -> Self {
        let original = bus.read::<PersistenceHandle>().cloned();
        let original_compensation = bus.read::<CompensationIdempotencyHandle>().cloned();
        let previous = bus.read::<ActiveObservation>().cloned();
        let nested = previous.is_some() || bus.has::<ActiveIamBoundary>();
        let config_scope = nested.then(|| ConfigurationScope::begin(bus));
        let iam_scope = IamScope::begin(bus);
        let previous_trace = bus.remove::<InvocationTrace>();
        bus.insert(InvocationTrace(format!(
            "{}:{}",
            bus.id,
            uuid::Uuid::new_v4()
        )));
        let cleanup_report = bus.remove::<crate::saga_report::SagaRollbackReport>();
        let cleanup = bus.remove::<crate::saga_report::SagaRollbackJournal>();
        let (previous_cleanup, previous_cleanup_report) = if nested {
            (cleanup, cleanup_report)
        } else {
            (None, None)
        };
        let observation = Arc::new(Observation::default());
        // A nested invocation runs inside its parent's cleanup window.
        if !nested && let Some(budget) = bus.read::<crate::persistence::CleanupBudget>() {
            observation.configure_cleanup(budget.0);
        }
        if let Some(handle) = &original {
            bus.insert(handle.observed(observation.clone()));
        }
        if let Some(handle) = &original_compensation {
            bus.insert(handle.observed(observation.clone()));
        }
        bus.insert(ActiveObservation(observation.clone()));
        Self {
            original,
            original_compensation,
            previous,
            nested,
            previous_trace,
            iam_scope,
            config_scope,
            previous_cleanup,
            previous_cleanup_report,
            observation,
        }
    }
    #[cfg(test)]
    pub(crate) fn finish<T>(self, bus: &mut Bus, result: T) -> ExecutionReport<T> {
        let report = self.build_report(bus, result);
        self.restore(bus);
        report
    }

    fn build_report<T>(&self, bus: &mut Bus, result: T) -> ExecutionReport<T> {
        bus.clear_access_policy();
        // Capture child ownership before restoring a parent's Bus observations.
        let cleanup = bus
            .read::<crate::saga_report::SagaRollbackJournal>()
            .map(|journal| journal.snapshot())
            .or_else(|| {
                bus.read::<crate::saga_report::SagaRollbackReport>()
                    .cloned()
            });
        if self.original.is_some() || self.original_compensation.is_some() {
            self.observation.report(result, self.original.is_some())
        } else {
            ExecutionReport::Unpersisted {
                result,
                cleanup: None,
            }
        }
        .with_cleanup(cleanup)
    }

    fn restore(self, bus: &mut Bus) {
        bus.clear_access_policy();
        if self.nested {
            // Move isolated child inputs before restoring the parent's exact stack.
            // These records do not own arbitrary borrowed child resources/handlers.
            if let Some(mut stack) = bus.remove::<ranvier_core::saga::SagaStack>() {
                if !stack.is_empty() {
                    let journal = bus
                        .read::<crate::saga_report::SagaRollbackJournal>()
                        .cloned()
                        .unwrap_or_else(|| {
                            let trace = bus
                                .read::<PersistenceTraceId>()
                                .map(|trace| trace.0.clone())
                                .or_else(|| {
                                    bus.read::<InvocationTrace>().map(|trace| trace.0.clone())
                                })
                                .unwrap_or_else(|| bus.id.to_string());
                            crate::saga_report::SagaRollbackJournal::new(&trace)
                        });
                    while let Some(task) = stack.pop() {
                        journal.push_uninvoked_task(task);
                    }
                    bus.insert(journal);
                }
            }
        }
        if let Some(original) = self.original {
            bus.insert(original);
        }
        if let Some(original) = self.original_compensation {
            bus.insert(original);
        }
        let _ = bus.remove::<InvocationTrace>();
        if let Some(trace) = self.previous_trace {
            bus.insert(trace);
        }
        self.iam_scope.restore(bus);
        if let Some(scope) = self.config_scope {
            scope.restore(bus);
        }
        if self.nested {
            let child = bus.remove::<crate::saga_report::SagaRollbackJournal>();
            let _ = bus.remove::<crate::saga_report::SagaRollbackReport>();
            // Keep the child journal only while it has unresolved tasks; a
            // resolved one releases any held stream custody first.
            let pending_child = child.filter(|journal| {
                let unresolved = journal.has_unresolved_tasks();
                #[cfg(feature = "streaming")]
                if !unresolved {
                    journal.release_custody();
                }
                unresolved
            });
            let mut parent = self.previous_cleanup;
            if let Some(child) = pending_child {
                let journal = parent.get_or_insert_with(|| {
                    let trace = bus
                        .read::<PersistenceTraceId>()
                        .map(|trace| trace.0.clone())
                        .or_else(|| bus.read::<InvocationTrace>().map(|trace| trace.0.clone()))
                        .unwrap_or_else(|| bus.id.to_string());
                    crate::saga_report::SagaRollbackJournal::new(&trace)
                });
                journal.retain_child(child);
            }
            if let Some(journal) = parent {
                bus.insert(journal);
            }
            if let Some(report) = self.previous_cleanup_report {
                bus.insert(report);
            }
        }
        if let Some(previous) = self.previous {
            bus.insert(previous);
        } else {
            let _ = bus.remove::<ActiveObservation>();
        }
    }
}

/// Exact control-plane state suspended across a framework initialization boundary.
struct ControlScope {
    access: ranvier_core::bus::BusAccessScope,
    token: Option<ranvier_core::cancellation::CancellationToken>,
}
impl ControlScope {
    fn begin(bus: &mut Bus) -> Self {
        Self {
            access: bus.take_access_scope(),
            token: bus.cancellation_token().cloned(),
        }
    }
    fn restore(self, bus: &mut Bus) {
        bus.replace_cancellation_token(self.token);
        bus.restore_access_scope(self.access);
    }
}

/// The `Circuit` span of the invocation that owns the Bus. The executor
/// inserts it; the owner records the execution report on it and drops it, so
/// the span closes only after the report is known.
#[derive(Clone)]
pub(crate) struct CircuitSpan {
    pub(crate) span: tracing::Span,
    pub(crate) circuit: String,
}

/// Owns the Bus borrow until the executor future and its child borrows are dropped.
pub(crate) struct InvocationOwner<'a> {
    bus: &'a mut Bus,
    session: Option<Session>,
    control: Option<ControlScope>,
    caller_timeline: bool,
    start_step: Option<crate::axon::StartStep>,
    resumption: Option<crate::axon::ResumptionState>,
    manual_jump: Option<crate::axon::ManualJump>,
    /// A parent invocation's span, restored when this invocation ends.
    parent_span: Option<CircuitSpan>,
    /// The Axon's own store was put on the Bus for this invocation only.
    own_store: bool,
}

/// Value of the `ranvier.persistence.report` span attribute.
fn report_name<T>(report: &ExecutionReport<T>) -> &'static str {
    match report {
        ExecutionReport::Unpersisted { .. } => "unpersisted",
        ExecutionReport::NotRequested { .. } => "not_requested",
        ExecutionReport::Recorded { .. } => "recorded",
        ExecutionReport::Unconfirmed { .. } => "unconfirmed",
        ExecutionReport::BlockedBeforeEffect { .. } => "blocked_before_effect",
    }
}

fn label_of<V: serde::Serialize>(value: &V) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => "unknown".to_owned(),
    }
}

/// Records the report on the span and emits the metric events that a
/// tracing-to-metrics layer (`ranvier-observe`) counts. Trace ids are never
/// metric attributes.
fn observe_report<T>(
    span: Option<&CircuitSpan>,
    observation: &Observation,
    report: &ExecutionReport<T>,
) {
    use crate::trace_context::{
        EFFECT_UNCONFIRMED, METRIC_EVENT_TARGET, PERSISTENCE_WRITE_UNCONFIRMED,
    };
    if let Some(span) = span {
        span.span
            .record("ranvier.persistence.report", report_name(report));
    }
    let (operation, effect) = match report {
        ExecutionReport::Unconfirmed {
            operation, effect, ..
        }
        | ExecutionReport::BlockedBeforeEffect {
            operation, effect, ..
        } => (operation, effect),
        _ => return,
    };
    if observation.has_unconfirmed_result_write() {
        tracing::warn!(
            target: METRIC_EVENT_TARGET,
            metric = EFFECT_UNCONFIRMED,
            circuit = %span.map_or("unknown", |span| span.circuit.as_str()),
            node = %observation.effect_node().unwrap_or_else(|| "unknown".to_owned()),
            "effect result write unconfirmed"
        );
    }
    tracing::warn!(
        target: METRIC_EVENT_TARGET,
        metric = PERSISTENCE_WRITE_UNCONFIRMED,
        operation = %label_of(operation),
        boundary = %label_of(effect),
        "persistence write unconfirmed"
    );
}

impl<'a> InvocationOwner<'a> {
    #[cfg(any(test, feature = "streaming"))]
    pub(crate) fn begin(bus: &'a mut Bus) -> Self {
        Self::begin_with_store(bus, None)
    }
    /// Begin an invocation that records in the Axon's own store
    /// (`Axon::with_persistence_store`) unless the Bus already holds a
    /// `PersistenceHandle`.
    pub(crate) fn begin_with_store(
        bus: &'a mut Bus,
        store: Option<&Arc<dyn PersistenceStore>>,
    ) -> Self {
        // Framework setup cannot run under a caller transition's guard. Own the
        // exact suspended guard and restore it only after all framework cleanup.
        let control = ControlScope::begin(bus);
        let caller_timeline = bus.read::<ranvier_core::timeline::Timeline>().is_some();
        let start_step = bus.remove::<crate::axon::StartStep>();
        let resumption = bus.remove::<crate::axon::ResumptionState>();
        // ManualJump is also a public caller input. Keep it visible during this
        // invocation, but restore it if persisted intervention replaces it.
        let manual_jump = bus.read::<crate::axon::ManualJump>().cloned();
        let parent_span = bus.remove::<CircuitSpan>();
        // Before the session, which observes the store's writes.
        let own_store = match store {
            Some(store) if !bus.has::<PersistenceHandle>() => {
                bus.insert(PersistenceHandle::from_arc(store.clone()));
                true
            }
            _ => false,
        };
        let session = Session::begin(bus);
        Self {
            bus,
            session: Some(session),
            control: Some(control),
            caller_timeline,
            start_step,
            resumption,
            manual_jump,
            parent_span,
            own_store,
        }
    }
    pub(crate) fn bus(&mut self) -> &mut Bus {
        self.bus
    }
    /// Snapshot the prefix report without restoring its live initialization context.
    /// The owner must remain alive until the terminal initializer returns or is dropped.
    #[cfg(feature = "streaming")]
    pub(crate) fn prefix_report<T>(&mut self, result: T) -> ExecutionReport<T> {
        match self.session.as_ref() {
            Some(session) => session.build_report(self.bus, result),
            None => unreachable!("invocation session is consumed only by finish"),
        }
    }
    pub(crate) fn finish<T>(mut self, result: T) -> ExecutionReport<T> {
        let report = match self.session.as_ref() {
            Some(session) => session.build_report(self.bus, result),
            None => unreachable!("invocation session is consumed only by finish"),
        };
        let span = self.bus.remove::<CircuitSpan>();
        if let Some(session) = self.session.as_ref() {
            observe_report(span.as_ref(), &session.observation, &report);
        }
        drop(span);
        if let Some(session) = self.session.take() {
            session.restore(self.bus);
        }
        report
    }
}

impl Drop for InvocationOwner<'_> {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            session.restore(self.bus);
        }
        if self.own_store {
            let _ = self.bus.remove::<PersistenceHandle>();
        }
        let _ = self.bus.remove::<crate::axon::StartStep>();
        let _ = self.bus.remove::<crate::axon::ResumptionState>();
        let _ = self.bus.remove::<crate::axon::ManualJump>();
        if let Some(jump) = self.manual_jump.take() {
            self.bus.insert(jump);
        }
        if let Some(start) = self.start_step.take() {
            self.bus.insert(start);
        }
        if let Some(resumption) = self.resumption.take() {
            self.bus.insert(resumption);
        }
        if !self.caller_timeline {
            let _ = self.bus.remove::<ranvier_core::timeline::Timeline>();
        }
        if let Some(control) = self.control.take() {
            control.restore(self.bus);
        }
        // A dropped (not finished) invocation closes its span without a report.
        let _ = self.bus.remove::<CircuitSpan>();
        if let Some(parent) = self.parent_span.take() {
            self.bus.insert(parent);
        }
    }
}

/// Validate detached admission with framework visibility, then restore caller policy.
#[cfg(feature = "streaming")]
pub(crate) fn has_stream_recovery_authority(bus: &mut Bus) -> bool {
    let access = bus.take_access_scope();
    let occupied = bus.has::<ActiveObservation>()
        || bus.has::<ActiveIamBoundary>()
        || bus.has::<InvocationTrace>()
        || bus.has::<ranvier_core::saga::SagaStack>()
        || bus.has::<crate::SagaRollbackJournal>()
        || bus.has::<crate::SagaRollbackReport>()
        || bus.has::<crate::nested_custody::RequiredOwnedCustody>()
        || bus.has::<crate::nested_custody::CustodyStore>()
        || bus.has::<crate::nested_custody::WeakCustodyClient>()
        || bus.has::<crate::streaming_recovery::ParentStreamCustody>();
    bus.restore_access_scope(access);
    occupied
}

#[cfg(all(test, feature = "streaming"))]
#[test]
fn stream_admission_detects_live_owner_and_preserves_it() {
    let mut bus = Bus::new();
    {
        let mut owner = InvocationOwner::begin(&mut bus);
        let trace = owner.bus().read::<InvocationTrace>().unwrap().0.clone();
        assert!(has_stream_recovery_authority(owner.bus()));
        assert_eq!(owner.bus().read::<InvocationTrace>().unwrap().0, trace);
        assert!(owner.bus().has::<ActiveObservation>());
    }
    assert!(!has_stream_recovery_authority(&mut bus));
}
