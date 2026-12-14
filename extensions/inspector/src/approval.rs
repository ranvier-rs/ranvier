//! Approval queue for operator actions that need a second person (O3).
//!
//! A request is bound to the trace, the revision it was planned on, a hash of
//! the action and an expiry time. It is approved at most once: approval
//! removes it under one lock. The requester cannot approve it, and agent
//! credentials cannot approve at all.
//!
//! Where requests are kept is an [`ApprovalStore`]. The default
//! [`ApprovalQueue`] keeps them in memory: a restart drops pending requests,
//! and each Inspector instance has its own queue. ranvier-runtime provides
//! PostgreSQL and Redis stores (`PostgresApprovalStore`,
//! `RedisApprovalStore`) for requests that must survive a restart or be shared
//! by several Inspector instances ([`crate::Inspector::with_approval_store`]).

use crate::ActionRequest;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// Default time a request waits for approval.
pub const DEFAULT_APPROVAL_TTL: Duration = Duration::from_secs(15 * 60);
/// Pending requests kept at most; older ones are refused beyond this.
pub const MAX_PENDING_APPROVALS: usize = 1024;

/// A request waiting for approval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingApproval {
    pub id: String,
    pub trace_id: String,
    pub action: Value,
    pub expected_revision: u64,
    pub reason: Option<String>,
    pub requested_by: String,
    /// SHA-256 over trace, revision and action; the approver sends it back to
    /// show which request they reviewed.
    pub hash: String,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    /// The plan shown to the approver (what will be written).
    pub plan: Value,
}

impl PendingApproval {
    /// A new request for `request` (whose `operator` is the requester),
    /// expiring `ttl` after `now_ms`.
    pub fn new(
        trace_id: &str,
        request: &ActionRequest,
        plan: Value,
        now_ms: u64,
        ttl: Duration,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            trace_id: trace_id.to_owned(),
            action: request.action.clone(),
            expected_revision: request.expected_revision,
            reason: request.reason.clone(),
            requested_by: request.operator.clone().unwrap_or_default(),
            hash: action_hash(trace_id, request.expected_revision, &request.action),
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(ttl.as_millis() as u64),
            plan,
        }
    }

    /// The action request to apply on approval (requester as operator).
    pub fn to_request(&self) -> ActionRequest {
        let mut request = ActionRequest::new(self.action.clone(), self.expected_revision);
        request.reason = self.reason.clone();
        request.operator = Some(self.requested_by.clone());
        request
    }

    /// The checks every store makes when `approver` approves with `hash`:
    /// expiry first, then requester, then hash.
    pub fn check_approval(
        &self,
        approver: &str,
        hash: &str,
        now_ms: u64,
    ) -> Result<(), ApprovalError> {
        if self.expires_at_ms <= now_ms {
            return Err(ApprovalError::Expired);
        }
        if self.requested_by == approver {
            return Err(ApprovalError::SelfApproval);
        }
        if self.hash != hash {
            return Err(ApprovalError::HashMismatch);
        }
        Ok(())
    }
}

/// Why an approval step was refused. `code` is stable on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprovalError {
    NotFound,
    Expired,
    HashMismatch,
    SelfApproval,
    AgentCannotApprove,
    QueueFull,
    /// The approval store could not be read or written (the reason is logged
    /// by the store, not sent).
    StoreUnavailable,
}

impl ApprovalError {
    pub fn code(self) -> &'static str {
        match self {
            Self::NotFound => "approval_not_found",
            Self::Expired => "approval_expired",
            Self::HashMismatch => "approval_hash_mismatch",
            Self::SelfApproval => "approver_is_requester",
            Self::AgentCannotApprove => "agent_cannot_approve",
            Self::QueueFull => "approval_queue_full",
            Self::StoreUnavailable => "approval_store_unavailable",
        }
    }

    pub fn status(self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Expired => StatusCode::GONE,
            Self::HashMismatch => StatusCode::CONFLICT,
            Self::SelfApproval | Self::AgentCannotApprove => StatusCode::FORBIDDEN,
            Self::QueueFull | Self::StoreUnavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
}

/// Where pending approval requests are kept.
///
/// `take` must check and remove a request atomically, so that a request is
/// approved at most once even when several Inspector instances share the
/// store. A refused approval leaves the request pending, except an expired
/// one, which is removed. `insert` refuses with [`ApprovalError::QueueFull`]
/// when [`MAX_PENDING_APPROVALS`] unexpired requests are pending.
#[async_trait]
pub trait ApprovalStore: Send + Sync {
    async fn insert(&self, item: PendingApproval, now_ms: u64) -> Result<(), ApprovalError>;
    /// Unexpired requests, oldest first.
    async fn pending(&self, now_ms: u64) -> Result<Vec<PendingApproval>, ApprovalError>;
    /// Approve `id` as `approver` with the reviewed `hash` and remove it.
    async fn take(
        &self,
        id: &str,
        approver: &str,
        hash: &str,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError>;
    /// Withdraw or reject `id`.
    async fn remove(&self, id: &str) -> Result<PendingApproval, ApprovalError>;
}

/// In-memory approval queue.
#[derive(Debug)]
pub struct ApprovalQueue {
    ttl: Duration,
    pending: Mutex<HashMap<String, PendingApproval>>,
}

impl Default for ApprovalQueue {
    fn default() -> Self {
        Self::new(DEFAULT_APPROVAL_TTL)
    }
}

impl ApprovalQueue {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            pending: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingApproval>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queue `request` (whose `operator` is the requester) with its plan.
    pub fn create(
        &self,
        trace_id: &str,
        request: ActionRequest,
        plan: Value,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError> {
        let item = PendingApproval::new(trace_id, &request, plan, now_ms, self.ttl);
        self.insert_now(item.clone(), now_ms)?;
        Ok(item)
    }

    fn insert_now(&self, item: PendingApproval, now_ms: u64) -> Result<(), ApprovalError> {
        let mut pending = self.lock();
        pending.retain(|_, item| item.expires_at_ms > now_ms);
        if pending.len() >= MAX_PENDING_APPROVALS {
            return Err(ApprovalError::QueueFull);
        }
        pending.insert(item.id.clone(), item);
        Ok(())
    }

    /// Pending, unexpired requests, oldest first.
    pub fn list(&self, now_ms: u64) -> Vec<PendingApproval> {
        let mut pending = self.lock();
        pending.retain(|_, item| item.expires_at_ms > now_ms);
        let mut items: Vec<_> = pending.values().cloned().collect();
        items.sort_by(|a, b| (a.created_at_ms, &a.id).cmp(&(b.created_at_ms, &b.id)));
        items
    }

    /// Approve: checks and removal happen under one lock, so a request is
    /// used at most once. A refused approval leaves the request pending,
    /// except an expired one, which is removed.
    pub fn take(
        &self,
        id: &str,
        approver: &str,
        approver_is_agent: bool,
        hash: &str,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError> {
        if approver_is_agent {
            return Err(ApprovalError::AgentCannotApprove);
        }
        let mut pending = self.lock();
        let item = pending.get(id).ok_or(ApprovalError::NotFound)?;
        if let Err(error) = item.check_approval(approver, hash, now_ms) {
            if error == ApprovalError::Expired {
                pending.remove(id);
            }
            return Err(error);
        }
        pending.remove(id).ok_or(ApprovalError::NotFound)
    }

    /// Withdraw or reject a pending request.
    pub fn reject(&self, id: &str) -> Result<PendingApproval, ApprovalError> {
        self.lock().remove(id).ok_or(ApprovalError::NotFound)
    }
}

#[async_trait]
impl ApprovalStore for ApprovalQueue {
    async fn insert(&self, item: PendingApproval, now_ms: u64) -> Result<(), ApprovalError> {
        self.insert_now(item, now_ms)
    }
    async fn pending(&self, now_ms: u64) -> Result<Vec<PendingApproval>, ApprovalError> {
        Ok(self.list(now_ms))
    }
    async fn take(
        &self,
        id: &str,
        approver: &str,
        hash: &str,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError> {
        ApprovalQueue::take(self, id, approver, false, hash, now_ms)
    }
    async fn remove(&self, id: &str) -> Result<PendingApproval, ApprovalError> {
        self.reject(id)
    }
}

/// Contract checks for an [`ApprovalStore`]: single use, requester and hash
/// binding, expiry, queue order. Store implementations run it in their
/// tests (`approval_store_contract(&store).await`).
pub async fn approval_store_contract(store: &dyn ApprovalStore) {
    let ttl = Duration::from_secs(60);
    let request = |operator: &str| {
        let mut request = ActionRequest::new(
            serde_json::json!({"action": "give_up", "fault": {"Fault": "x"}}),
            3,
        );
        request.operator = Some(operator.into());
        request
    };
    let base = 1_000_000;
    let first = PendingApproval::new("t1", &request("alice"), Value::Null, base, ttl);
    let second = PendingApproval::new("t2", &request("carol"), Value::Null, base + 1, ttl);
    store.insert(first.clone(), base).await.unwrap();
    store.insert(second.clone(), base + 1).await.unwrap();
    let listed: Vec<String> = store
        .pending(base + 2)
        .await
        .unwrap()
        .into_iter()
        .map(|item| item.id)
        .filter(|id| *id == first.id || *id == second.id)
        .collect();
    assert_eq!(
        listed,
        vec![first.id.clone(), second.id.clone()],
        "oldest first"
    );

    let take = |approver: &'static str, hash: String| {
        let id = first.id.clone();
        async move { store.take(&id, approver, &hash, base + 2).await }
    };
    assert_eq!(
        take("alice", first.hash.clone()).await.unwrap_err(),
        ApprovalError::SelfApproval
    );
    assert_eq!(
        take("bob", "wrong".into()).await.unwrap_err(),
        ApprovalError::HashMismatch
    );
    let taken = take("bob", first.hash.clone()).await.unwrap();
    assert_eq!(taken, first, "the stored request comes back unchanged");
    assert_eq!(
        take("bob", first.hash.clone()).await.unwrap_err(),
        ApprovalError::NotFound
    );

    assert_eq!(store.remove(&second.id).await.unwrap().id, second.id);
    assert_eq!(
        store.remove(&second.id).await.unwrap_err(),
        ApprovalError::NotFound
    );

    let short = PendingApproval::new(
        "t3",
        &request("alice"),
        Value::Null,
        base,
        Duration::from_millis(10),
    );
    store.insert(short.clone(), base).await.unwrap();
    assert_eq!(
        store
            .take(&short.id, "bob", &short.hash, base + 10)
            .await
            .unwrap_err(),
        ApprovalError::Expired
    );
    assert!(
        !store
            .pending(base + 10)
            .await
            .unwrap()
            .iter()
            .any(|item| item.id == short.id),
        "expired requests are not listed"
    );
}

/// SHA-256 (hex) over trace id, revision and the action JSON.
pub fn action_hash(trace_id: &str, revision: u64, action: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(trace_id.as_bytes());
    hasher.update([0]);
    hasher.update(revision.to_be_bytes());
    hasher.update([0]);
    hasher.update(serde_json::to_vec(action).unwrap_or_default());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(operator: &str) -> ActionRequest {
        let mut request = ActionRequest::new(
            serde_json::json!({"action": "give_up", "fault": {"Fault": "x"}}),
            3,
        );
        request.operator = Some(operator.into());
        request
    }

    #[test]
    fn approval_is_single_use_and_bound_to_people_and_hash() {
        let queue = ApprovalQueue::new(Duration::from_secs(60));
        let item = queue
            .create("t1", request("alice"), Value::Null, 1_000)
            .unwrap();
        assert_eq!(queue.list(1_000).len(), 1);
        assert_eq!(
            queue
                .take(&item.id, "bot", true, &item.hash, 1_001)
                .unwrap_err(),
            ApprovalError::AgentCannotApprove
        );
        assert_eq!(
            queue
                .take(&item.id, "alice", false, &item.hash, 1_001)
                .unwrap_err(),
            ApprovalError::SelfApproval
        );
        assert_eq!(
            queue
                .take(&item.id, "bob", false, "wrong", 1_001)
                .unwrap_err(),
            ApprovalError::HashMismatch
        );
        let taken = queue
            .take(&item.id, "bob", false, &item.hash, 1_001)
            .unwrap();
        assert_eq!(taken.requested_by, "alice");
        assert_eq!(
            queue
                .take(&item.id, "bob", false, &item.hash, 1_002)
                .unwrap_err(),
            ApprovalError::NotFound
        );
    }

    #[test]
    fn expired_requests_are_refused_and_dropped() {
        let queue = ApprovalQueue::new(Duration::from_millis(10));
        let item = queue
            .create("t1", request("alice"), Value::Null, 1_000)
            .unwrap();
        assert_eq!(
            queue
                .take(&item.id, "bob", false, &item.hash, 1_010)
                .unwrap_err(),
            ApprovalError::Expired
        );
        assert!(queue.list(1_010).is_empty());
    }

    #[tokio::test]
    async fn in_memory_queue_meets_the_store_contract() {
        approval_store_contract(&ApprovalQueue::default()).await;
    }

    #[test]
    fn requests_round_trip_through_json() {
        let item = PendingApproval::new(
            "t1",
            &request("alice"),
            serde_json::json!({"batch": 1}),
            5,
            DEFAULT_APPROVAL_TTL,
        );
        let back: PendingApproval =
            serde_json::from_str(&serde_json::to_string(&item).unwrap()).unwrap();
        assert_eq!(back, item);
        let request = back.to_request();
        assert_eq!(request.operator.as_deref(), Some("alice"));
        assert_eq!(request.expected_revision, 3);
    }

    #[test]
    fn hash_binds_trace_revision_and_action() {
        let action = serde_json::json!({"action": "complete"});
        let base = action_hash("t1", 3, &action);
        assert_ne!(base, action_hash("t2", 3, &action));
        assert_ne!(base, action_hash("t1", 4, &action));
        assert_ne!(
            base,
            action_hash("t1", 3, &serde_json::json!({"action": "give_up"}))
        );
        assert_eq!(base.len(), 64);
    }
}
