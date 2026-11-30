use std::collections::{HashMap, VecDeque};

use super::{TraceRecord, TraceRegistryStats, TraceStatus, epoch_ms};

pub(super) struct TraceRegistryStorage {
    active: HashMap<String, TraceRecord>,
    recent: VecDeque<TraceRecord>,
    max_recent: usize,
    trace_ttl_ms: u64,
    next_expiry_at_ms: Option<u64>,
    ttl_pruned: u64,
    capacity_evicted: u64,
}

impl TraceRegistryStorage {
    pub(super) fn new(max_recent: usize, trace_ttl_ms: u64) -> Self {
        Self {
            active: HashMap::new(),
            recent: VecDeque::new(),
            max_recent,
            trace_ttl_ms,
            next_expiry_at_ms: None,
            ttl_pruned: 0,
            capacity_evicted: 0,
        }
    }

    /// Registers one execution and returns its record key (pass it to
    /// [`Self::complete`]). With `trace_id`, the record shows that id (the
    /// application's trace id, so the list, the state query and the live
    /// debugger agree); otherwise a new id is generated. The key is unique per
    /// execution, so executions sharing a trace id (nested, concurrent,
    /// retried) keep their own records.
    pub(super) fn register(&mut self, circuit: String, trace_id: Option<String>) -> Option<String> {
        self.prune_expired();
        if self.max_recent == 0 {
            return None;
        }
        while self.active.len() >= self.max_recent {
            let oldest = self
                .active
                .iter()
                .min_by_key(|(_, record)| record.started_at)
                .map(|(trace_id, _)| trace_id.clone());
            let Some(oldest) = oldest else {
                break;
            };
            self.active.remove(&oldest);
            self.capacity_evicted = self.capacity_evicted.saturating_add(1);
        }
        let unique = uuid::Uuid::new_v4();
        let (record_key, trace_id) = match trace_id {
            Some(trace_id) => (format!("{trace_id}#{unique}"), trace_id),
            None => {
                let generated = format!("{}-{}", circuit.replace(' ', "_").to_lowercase(), unique);
                (generated.clone(), generated)
            }
        };
        let started_at = epoch_ms();
        if self.trace_ttl_ms > 0 {
            let expires_at = started_at
                .saturating_add(self.trace_ttl_ms)
                .saturating_add(1);
            self.next_expiry_at_ms = Some(
                self.next_expiry_at_ms
                    .map_or(expires_at, |current| current.min(expires_at)),
            );
        }
        self.active.insert(
            record_key.clone(),
            TraceRecord {
                trace_id: trace_id.clone(),
                circuit,
                status: TraceStatus::Active,
                started_at,
                finished_at: None,
                duration_ms: None,
                outcome_type: None,
            },
        );
        Some(record_key)
    }

    pub(super) fn complete(
        &mut self,
        record_key: &str,
        outcome_type: Option<String>,
        duration_ms: Option<u64>,
    ) {
        self.prune_expired();
        if let Some(mut record) = self.active.remove(record_key) {
            record.finished_at = Some(epoch_ms());
            record.duration_ms = duration_ms;
            record.outcome_type = outcome_type.clone();
            record.status = if outcome_type.as_deref() == Some("Fault") {
                TraceStatus::Faulted
            } else {
                TraceStatus::Completed
            };

            self.recent.push_back(record);
            while self.recent.len() > self.max_recent {
                self.recent.pop_front();
                self.capacity_evicted = self.capacity_evicted.saturating_add(1);
            }
        }
    }

    fn prune_expired(&mut self) {
        if self.trace_ttl_ms == 0 {
            return;
        }
        let now = epoch_ms();
        // Avoid scanning either collection until the earliest known record can
        // actually expire. The cached deadline may be conservatively stale
        // after capacity eviction, which causes at most one extra scan rather
        // than a scan on every trace.
        if self
            .next_expiry_at_ms
            .is_some_and(|next_expiry| now < next_expiry)
        {
            return;
        }
        let cutoff = now.saturating_sub(self.trace_ttl_ms);
        let active_before = self.active.len();
        self.active.retain(|_, record| record.started_at >= cutoff);
        let pruned_active =
            u64::try_from(active_before.saturating_sub(self.active.len())).unwrap_or(u64::MAX);
        self.ttl_pruned = self.ttl_pruned.saturating_add(pruned_active);
        let recent_before = self.recent.len();
        self.recent.retain(|record| record.started_at >= cutoff);
        let pruned_recent =
            u64::try_from(recent_before.saturating_sub(self.recent.len())).unwrap_or(u64::MAX);
        self.ttl_pruned = self.ttl_pruned.saturating_add(pruned_recent);
        self.next_expiry_at_ms = self
            .active
            .values()
            .chain(self.recent.iter())
            .map(|record| {
                record
                    .started_at
                    .saturating_add(self.trace_ttl_ms)
                    .saturating_add(1)
            })
            .min();
    }

    pub(super) fn list_all(&self) -> Vec<TraceRecord> {
        let mut result: Vec<TraceRecord> = self.active.values().cloned().collect();
        result.extend(self.recent.iter().cloned());
        result.sort_by_key(|record| std::cmp::Reverse(record.started_at));
        result
    }

    pub(super) fn active_count(&self) -> usize {
        self.active.len()
    }

    pub(super) fn recent_count(&self) -> usize {
        self.recent.len()
    }

    pub(super) fn stats(&self) -> TraceRegistryStats {
        TraceRegistryStats {
            active_count: self.active.len(),
            recent_count: self.recent.len(),
            max_recent: self.max_recent,
            ttl_pruned: self.ttl_pruned,
            capacity_evicted: self.capacity_evicted,
        }
    }

    pub(super) fn has_config(&self, max_recent: usize, trace_ttl_ms: u64) -> bool {
        self.max_recent == max_recent && self.trace_ttl_ms == trace_ttl_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_buffer_evicts_oldest() {
        let mut registry = TraceRegistryStorage::new(3, 0);

        for i in 0..5 {
            let record = TraceRecord {
                trace_id: format!("t-{i}"),
                circuit: "Test".to_string(),
                status: TraceStatus::Completed,
                started_at: 1000 + i * 100,
                finished_at: Some(1100 + i * 100),
                duration_ms: Some(100),
                outcome_type: Some("Next".to_string()),
            };
            registry.recent.push_back(record);
            while registry.recent.len() > registry.max_recent {
                registry.recent.pop_front();
                registry.capacity_evicted = registry.capacity_evicted.saturating_add(1);
            }
        }

        assert_eq!(registry.recent_count(), 3);
        assert_eq!(registry.recent.front().unwrap().trace_id, "t-2");
        assert_eq!(registry.recent.back().unwrap().trace_id, "t-4");
        let stats = registry.stats();
        assert_eq!(stats.capacity_evicted, 2);
        assert_eq!(stats.ttl_pruned, 0);
    }

    #[test]
    fn active_registry_is_capacity_bounded() {
        let mut registry = TraceRegistryStorage::new(2, 60_000);
        let _ = registry.register("one".to_string(), None);
        let _ = registry.register("two".to_string(), None);
        let _ = registry.register("three".to_string(), None);

        assert_eq!(registry.active_count(), 2);
        assert_eq!(registry.stats().capacity_evicted, 1);
    }

    #[test]
    fn active_registry_prunes_expired_entries() {
        let mut registry = TraceRegistryStorage::new(10, 1_000);
        let _ = registry.register("expired".to_string(), None);
        for record in registry.active.values_mut() {
            record.started_at = epoch_ms().saturating_sub(2_000);
        }
        registry.next_expiry_at_ms = None;

        let _ = registry.register("fresh".to_string(), None);

        assert_eq!(registry.active_count(), 1);
        assert_eq!(registry.stats().ttl_pruned, 1);
    }

    #[test]
    fn ttl_prunes_expired() {
        let now = epoch_ms();
        let mut registry = TraceRegistryStorage::new(100, 1000);

        registry.recent.push_back(TraceRecord {
            trace_id: "old".to_string(),
            circuit: "Test".to_string(),
            status: TraceStatus::Completed,
            started_at: now.saturating_sub(2000),
            finished_at: Some(now.saturating_sub(1900)),
            duration_ms: Some(100),
            outcome_type: Some("Next".to_string()),
        });
        registry.recent.push_back(TraceRecord {
            trace_id: "fresh".to_string(),
            circuit: "Test".to_string(),
            status: TraceStatus::Completed,
            started_at: now,
            finished_at: Some(now + 100),
            duration_ms: Some(100),
            outcome_type: Some("Next".to_string()),
        });

        registry.prune_expired();
        assert_eq!(registry.recent_count(), 1);
        assert_eq!(registry.recent.front().unwrap().trace_id, "fresh");
        assert_eq!(registry.stats().ttl_pruned, 1);
    }

    #[test]
    fn ttl_prunes_out_of_order_recent_records() {
        let now = epoch_ms();
        let mut registry = TraceRegistryStorage::new(100, 1_000);
        registry.recent.push_back(TraceRecord {
            trace_id: "fresh".to_string(),
            circuit: "Test".to_string(),
            status: TraceStatus::Completed,
            started_at: now,
            finished_at: Some(now),
            duration_ms: Some(0),
            outcome_type: Some("Next".to_string()),
        });
        registry.recent.push_back(TraceRecord {
            trace_id: "late-old".to_string(),
            circuit: "Test".to_string(),
            status: TraceStatus::Completed,
            started_at: now.saturating_sub(2_000),
            finished_at: Some(now),
            duration_ms: Some(2_000),
            outcome_type: Some("Next".to_string()),
        });

        registry.prune_expired();
        assert_eq!(registry.recent_count(), 1);
        assert_eq!(registry.recent.front().unwrap().trace_id, "fresh");
        assert_eq!(registry.stats().ttl_pruned, 1);
    }

    #[test]
    fn config_defaults() {
        let config = super::super::TraceRegistryConfig::default();
        assert_eq!(config.max_traces, 10_000);
        assert_eq!(config.trace_ttl, std::time::Duration::from_secs(3600));
    }

    #[test]
    fn public_wrapper_forwards_registry_configuration() {
        let registry = super::super::ActiveTraceRegistry::with_config(7, 500);
        assert_eq!(registry.stats().max_recent, 7);
        assert_eq!(registry.stats().active_count, 0);
        assert_eq!(registry.stats().recent_count, 0);
    }

    #[test]
    fn executions_sharing_an_application_trace_id_keep_their_own_records() {
        let mut registry = TraceRegistryStorage::new(10, 60_000);
        let outer = registry
            .register("Outer".to_string(), Some("app-trace".to_string()))
            .expect("outer key");
        let inner = registry
            .register("Inner".to_string(), Some("app-trace".to_string()))
            .expect("inner key");
        assert_ne!(outer, inner, "each execution has its own record");
        assert_eq!(registry.active_count(), 2);
        assert!(
            registry
                .list_all()
                .iter()
                .all(|r| r.trace_id == "app-trace")
        );

        // The inner execution finishing does not finish the outer one.
        registry.complete(&inner, Some("Next".to_string()), Some(1));
        assert_eq!(registry.active_count(), 1);
        registry.complete(&outer, Some("Fault".to_string()), Some(2));
        let records = registry.list_all();
        assert_eq!(records.len(), 2);
        assert!(
            records
                .iter()
                .any(|r| r.circuit == "Outer" && r.status == TraceStatus::Faulted)
        );
    }

    #[test]
    fn concurrent_completions_are_correlated_by_trace_id() {
        let mut registry = TraceRegistryStorage::new(10, 60_000);
        let first = registry
            .register("same-circuit".to_string(), None)
            .expect("first trace id");
        let second = registry
            .register("same-circuit".to_string(), None)
            .expect("second trace id");

        registry.complete(&first, Some("Fault".to_string()), Some(7));
        assert_eq!(registry.active_count(), 1);
        assert!(registry.active.contains_key(&second));
        assert_eq!(
            registry
                .recent
                .back()
                .map(|record| record.trace_id.as_str()),
            Some(first.as_str())
        );
        assert_eq!(
            registry.recent.back().map(|record| &record.status),
            Some(&TraceStatus::Faulted)
        );

        registry.complete(&second, Some("Next".to_string()), Some(3));
        assert_eq!(registry.active_count(), 0);
        assert_eq!(registry.recent_count(), 2);
    }

    #[test]
    fn cached_expiry_skips_scan_until_a_record_can_expire() {
        let mut registry = TraceRegistryStorage::new(10, 60_000);
        let trace_id = registry
            .register("bounded-scan".to_string(), None)
            .expect("trace id");
        let cached_expiry = registry.next_expiry_at_ms;
        if let Some(record) = registry.active.get_mut(&trace_id) {
            record.started_at = epoch_ms().saturating_sub(61_000);
        }

        registry.prune_expired();
        assert_eq!(registry.active_count(), 1);
        assert_eq!(registry.next_expiry_at_ms, cached_expiry);

        registry.next_expiry_at_ms = None;
        registry.prune_expired();
        assert_eq!(registry.active_count(), 0);
        assert_eq!(registry.stats().ttl_pruned, 1);
    }
}
