//! Development-time execution control (pause, step, breakpoints).
//!
//! **Deprecated in 0.55; removed in 0.56** together with the Inspector debug
//! routes that use it. Operator actions on a stopped workflow are separate and
//! stay.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use tokio::sync::Notify;

/// Current execution state of the debugger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebugState {
    /// Execution is proceeding normally.
    Running,
    /// Execution is currently paused at a node.
    Paused,
}

impl DebugState {
    fn as_u8(self) -> u8 {
        match self {
            DebugState::Running => 0,
            DebugState::Paused => 1,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => DebugState::Paused,
            _ => DebugState::Running,
        }
    }
}

/// A controller used to manage breakpoints and execution flow for a running Axon.
///
/// This is typically stored in the `Bus` to allow the Axon runtime to check
/// for pause-points between node executions.
#[derive(Clone)]
pub struct DebugControl {
    inner: Arc<DebugControlInner>,
}

struct DebugControlInner {
    breakpoints: parking_lot::Mutex<HashSet<String>>,
    pause_next: AtomicBool,
    notify: Notify,
    state: AtomicU8,
}

impl DebugControl {
    /// Create a new DebugControl in the 'Running' state with no breakpoints.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(DebugControlInner {
                breakpoints: parking_lot::Mutex::new(HashSet::new()),
                pause_next: AtomicBool::new(false),
                notify: Notify::new(),
                state: AtomicU8::new(DebugState::Running.as_u8()),
            }),
        }
    }

    /// Add a breakpoint for a specific node ID.
    pub fn set_breakpoint(&self, node_id: String) {
        self.inner.breakpoints.lock().insert(node_id);
    }

    /// Remove a breakpoint for a specific node ID.
    pub fn remove_breakpoint(&self, node_id: &str) {
        self.inner.breakpoints.lock().remove(node_id);
    }

    /// Request execution to pause at the next available node.
    pub fn pause(&self) {
        self.inner.pause_next.store(true, Ordering::Release);
    }

    /// Resume execution from a paused state.
    pub fn resume(&self) {
        self.inner.pause_next.store(false, Ordering::Release);
        self.inner
            .state
            .store(DebugState::Running.as_u8(), Ordering::Release);
        self.inner.notify.notify_waiters();
    }

    /// Resume execution but pause again at the very next node.
    pub fn step(&self) {
        self.inner.pause_next.store(true, Ordering::Release);
        self.inner
            .state
            .store(DebugState::Running.as_u8(), Ordering::Release);
        self.inner.notify.notify_waiters();
    }

    /// Check if the current node should trigger a pause.
    ///
    /// This consumes the internal "pause_next" flag if it was set.
    pub fn should_pause(&self, node_id: &str) -> bool {
        let breakpoints = self.inner.breakpoints.lock();
        let hit_breakpoint = breakpoints.contains(node_id);
        let pause_requested = self.inner.pause_next.load(Ordering::Acquire);

        if hit_breakpoint || pause_requested {
            self.inner.pause_next.store(false, Ordering::Release);
            true
        } else {
            false
        }
    }

    /// Explicitly transition to Paused state and wait for a resume signal.
    pub async fn wait(&self) {
        // Register as a waiter before publishing `Paused`. `resume()` and
        // `step()` use `notify_waiters`, which wakes only registered waiters:
        // a resume between publishing `Paused` and registering was lost,
        // leaving the execution paused while the state said `Running`.
        let notified = self.inner.notify.notified();
        let mut notified = std::pin::pin!(notified);
        notified.as_mut().enable();
        self.inner
            .state
            .store(DebugState::Paused.as_u8(), Ordering::Release);
        notified.await;
    }

    /// Whether a pause has been requested (by `pause()` or `step()`) and not
    /// yet taken at a node.
    pub fn pause_requested(&self) -> bool {
        self.inner.pause_next.load(Ordering::Acquire)
    }

    /// Check if the current node requires a pause and wait if so.
    ///
    /// Deprecated in favor of manual should_pause + wait for better event timing.
    pub async fn wait_if_needed(&self, node_id: &str) {
        if self.should_pause(node_id) {
            self.wait().await;
        }
    }

    /// Whether `other` is the same control (a clone of it), not merely equal.
    pub fn same_as(&self, other: &DebugControl) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Get the current debugger state.
    pub fn state(&self) -> DebugState {
        DebugState::from_u8(self.inner.state.load(Ordering::Acquire))
    }

    /// List all currently set breakpoint node IDs.
    pub fn list_breakpoints(&self) -> Vec<String> {
        self.inner.breakpoints.lock().iter().cloned().collect()
    }
}

impl Default for DebugControl {
    fn default() -> Self {
        Self::new()
    }
}
