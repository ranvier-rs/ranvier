//! Approval queue for operator actions that need a second person (O3).
//!
//! A request is bound to the trace, the revision it was planned on, a hash of
//! the action and an expiry time. It is approved at most once: approval
//! removes it under one lock. The requester cannot approve it, and agent
//! credentials cannot approve at all. The queue is held in memory; a restart
//! drops pending requests, which then have to be requested again.

use crate::ActionRequest;
use serde::Serialize;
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
#[derive(Debug, Clone, Serialize)]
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
    #[serde(skip)]
    pub(crate) request: ActionRequest,
}

/// Why an approval step was refused. `code` is stable on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalError {
    NotFound,
    Expired,
    HashMismatch,
    SelfApproval,
    AgentCannotApprove,
    QueueFull,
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
        }
    }

    pub fn status(self) -> axum::http::StatusCode {
        use axum::http::StatusCode;
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Expired => StatusCode::GONE,
            Self::HashMismatch => StatusCode::CONFLICT,
            Self::SelfApproval | Self::AgentCannotApprove => StatusCode::FORBIDDEN,
            Self::QueueFull => StatusCode::SERVICE_UNAVAILABLE,
        }
    }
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
        let mut pending = self.lock();
        pending.retain(|_, item| item.expires_at_ms > now_ms);
        if pending.len() >= MAX_PENDING_APPROVALS {
            return Err(ApprovalError::QueueFull);
        }
        let item = PendingApproval {
            id: uuid::Uuid::new_v4().to_string(),
            trace_id: trace_id.to_owned(),
            action: request.action.clone(),
            expected_revision: request.expected_revision,
            reason: request.reason.clone(),
            requested_by: request.operator.clone().unwrap_or_default(),
            hash: action_hash(trace_id, request.expected_revision, &request.action),
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(self.ttl.as_millis() as u64),
            plan,
            request,
        };
        pending.insert(item.id.clone(), item.clone());
        Ok(item)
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
        if item.expires_at_ms <= now_ms {
            pending.remove(id);
            return Err(ApprovalError::Expired);
        }
        if item.requested_by == approver {
            return Err(ApprovalError::SelfApproval);
        }
        if item.hash != hash {
            return Err(ApprovalError::HashMismatch);
        }
        pending.remove(id).ok_or(ApprovalError::NotFound)
    }

    /// Withdraw or reject a pending request.
    pub fn reject(&self, id: &str) -> Result<PendingApproval, ApprovalError> {
        self.lock().remove(id).ok_or(ApprovalError::NotFound)
    }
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
