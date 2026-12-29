//! Journals in the memory of the process, for tests and trying things out.

use super::backend::Backend;
use super::{
    Appended, Beat, Beside, Call, Change, Changed, Changes, Ends, Head, Loaded, Result, StoreError,
    VALUE_LIMIT, Work,
};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Request, Time};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio::time::Instant;
use uuid::Uuid;

/// Keeps journals in the memory of the process. It has the rules of the store
/// for PostgreSQL, so that a workflow without SQL can be tested with it, and
/// forgets everything with the process.
#[derive(Clone)]
pub struct MemoryStore {
    inner: Arc<Mutex<Inner>>,
    changes: broadcast::Sender<Changed>,
    /// Its clock follows that of the runtime, which a test can move.
    began: (Time, Instant),
}

#[derive(Default)]
struct Inner {
    executions: BTreeMap<String, Execution>,
    plans: HashMap<String, Arc<Plan>>,
    runners: HashMap<Uuid, Seen>,
    /// Executions that are being claimed.
    held: Vec<String>,
}

struct Execution {
    revision: u64,
    workflow: String,
    head: Head,
    records: Vec<(Uuid, Record)>,
}

struct Seen {
    at: Instant,
    plans: Vec<String>,
}

/// An execution that nobody else can claim meanwhile.
pub struct Hold {
    store: MemoryStore,
    id: String,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.store.lock().held.retain(|id| *id != self.id);
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MemoryStore")
    }
}

impl MemoryStore {
    /// An empty store.
    ///
    /// # Panics
    ///
    /// Outside of a Tokio runtime, if its clock is paused in tests.
    pub fn new() -> Self {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Self {
            inner: Arc::default(),
            changes: broadcast::channel(1024).0,
            began: (Time(since.as_millis() as i64), Instant::now()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> Time {
        self.began.0.after(self.began.1.elapsed())
    }
}

impl Inner {
    /// Writes a change that fits; the new revision.
    fn write(&mut self, change: &Change) -> u64 {
        if let Some(plan) = &change.birth {
            let known = self.plans.entry(plan.fingerprint());
            known.or_insert_with(|| plan.clone());
        }
        let execution = self.executions.entry(change.id.clone());
        let execution = execution.or_insert_with(|| Execution {
            revision: 0,
            workflow: change
                .birth
                .as_ref()
                .map_or_else(String::new, |plan| plan.name.clone()),
            head: change.head.clone(),
            records: Vec::new(),
        });
        execution.revision += 1;
        execution.head = change.head.clone();
        let records = change.records.iter().cloned();
        let records = records.map(|record| (change.write, record));
        execution.records.extend(records);
        execution.revision
    }

    /// Something new for an execution that has not ended; its new revision.
    fn touch(&mut self, id: &str, record: Option<(Uuid, Record)>) -> Option<u64> {
        let execution = self.executions.get_mut(id)?;
        if execution.head.phase.has_ended() {
            return None;
        }
        execution.revision += 1;
        execution.head.wake_at = Some(Time::AT_ONCE);
        execution.head.stands = false;
        execution.records.extend(record);
        Some(execution.revision)
    }
}

impl Execution {
    fn loaded(&self, id: &str) -> Loaded {
        Loaded {
            id: id.to_owned(),
            revision: self.revision,
            workflow: self.workflow.clone(),
            head: self.head.clone(),
            records: self
                .records
                .iter()
                .map(|(_, record)| record.clone())
                .collect(),
            unread: None,
        }
    }
}

impl Backend for MemoryStore {
    type Hold = Hold;

    type Lent = Infallible;

    fn lends(&self) -> bool {
        false
    }

    async fn lend(&self, _: Duration) -> Result<(Work, Infallible)> {
        unreachable!("a runner with such a step cannot be made")
    }

    fn back(&self, lent: Infallible) -> Result<Hold, Infallible> {
        match lent {}
    }

    async fn roll_back(&self, _: Hold) -> Result<bool> {
        Ok(true)
    }

    async fn cut_off(&self, lent: Infallible) -> Result<bool> {
        match lent {}
    }

    async fn append(&self, hold: Option<Hold>, change: &Change) -> Result<Appended<Hold>> {
        let mut inner = self.lock();
        let revision = inner
            .executions
            .get(&change.id)
            .map_or(0, |execution| execution.revision);
        if revision != change.expect {
            return Ok(Appended::Changed(hold));
        }
        if revision == 0 && change.birth.is_none() {
            return Err(StoreError::NotFound);
        }
        let is_taken = |beside: &Beside| match beside {
            Beside::Start(child) => inner.executions.contains_key(&child.id),
            Beside::Cancel { .. } => false,
        };
        if change.beside.iter().any(is_taken) {
            return Err(StoreError::Corrupt("a child is there already".into()));
        }
        let mut written = Vec::new();
        for beside in &change.beside {
            let revision = match beside {
                Beside::Start(child) => Some((&child.id, inner.write(child))),
                Beside::Cancel { id, by } => {
                    let record = Record::Requested {
                        what: Request::Cancel,
                        by: by.clone(),
                    };
                    let record = Some((change.write, record));
                    inner.touch(id, record).map(|revision| (id, revision))
                }
            };
            written.extend(revision.map(|(id, revision)| (id, revision, Call::Runners)));
        }
        written.push((&change.id, inner.write(change), change.calls));
        if let Some(parent) = &change.wakes {
            let woken = inner.touch(parent, None);
            written.extend(woken.map(|revision| (parent, revision, Call::Runners)));
        }
        drop(inner);
        drop(hold);
        for (id, revision, calls) in written {
            _ = self.changes.send(Changed::One {
                id: id.as_str().into(),
                revision,
                calls,
            });
        }
        Ok(Appended::Written)
    }

    async fn is_written(&self, id: &str, write: Uuid) -> Result<bool> {
        let inner = self.lock();
        let execution = inner.executions.get(id);
        Ok(execution.is_some_and(|execution| execution.records.iter().any(|(by, _)| *by == write)))
    }

    async fn load(&self, _: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>> {
        Ok(self
            .lock()
            .executions
            .get(id)
            .map(|execution| execution.loaded(id)))
    }

    async fn ends(&self, _: Option<&mut Hold>, ids: &[String]) -> Result<Ends> {
        let inner = self.lock();
        let end = |id: &String| {
            let records = &inner.executions.get(id)?.records;
            records.iter().rev().find_map(|(_, record)| match record {
                Record::Ended(end) => Some((id.clone(), end.clone())),
                _ => None,
            })
        };
        Ok(Ends(ids.iter().filter_map(end).collect()))
    }

    async fn plan(&self, _: Option<&mut Hold>, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        Ok(self.lock().plans.get(fingerprint).cloned())
    }

    async fn register(&self, runner: Uuid, _: &str, plans: &[Arc<Plan>]) -> Result<()> {
        let mut inner = self.lock();
        let mut names = Vec::new();
        for plan in plans {
            let fingerprint = plan.fingerprint();
            inner
                .plans
                .entry(fingerprint.clone())
                .or_insert_with(|| plan.clone());
            names.push(fingerprint);
        }
        inner.runners.insert(
            runner,
            Seen {
                at: Instant::now(),
                plans: names,
            },
        );
        Ok(())
    }

    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        let mut inner = self.lock();
        let Some(seen) = inner.runners.get_mut(&runner) else {
            return Ok(None);
        };
        seen.at = Instant::now();
        let owned = inner
            .executions
            .iter()
            .filter(|(_, execution)| execution.head.owner == Some(runner))
            .map(|(id, execution)| (id.clone(), execution.revision))
            .collect();
        Ok(Some(Beat {
            now: self.now(),
            owned,
        }))
    }

    async fn leave(&self, runner: Uuid) -> Result<()> {
        self.lock().runners.remove(&runner);
        Ok(())
    }

    async fn claim(
        &self,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, Hold)>> {
        let now = self.now();
        let mut inner = self.lock();
        let Some(seen) = inner.runners.get(&runner) else {
            return Ok(None);
        };
        let is_dead = |owner: &Uuid| {
            let seen = inner.runners.get(owner);
            seen.is_none_or(|seen| seen.at.elapsed() >= dead_after)
        };
        let waits = |(id, execution): &(&String, &Execution)| {
            let head = &execution.head;
            let is_free = match &head.owner {
                None => head.wake_at.is_some_and(|time| time <= now),
                Some(owner) => is_dead(owner),
            };
            is_free
                && !head.phase.has_ended()
                && seen.plans.contains(&head.plan)
                && !inner.held.contains(id)
                && !except.contains(id)
        };
        let found = inner
            .executions
            .iter()
            .filter(waits)
            .min_by_key(|(_, execution)| execution.head.wake_at);
        let Some(loaded) = found.map(|(id, execution)| execution.loaded(id)) else {
            return Ok(None);
        };
        let id = loaded.id.clone();
        inner.held.push(id.clone());
        Ok(Some((
            loaded,
            Hold {
                store: self.clone(),
                id,
            },
        )))
    }

    fn changes(&self) -> Changes {
        self.changes.subscribe()
    }

    fn value_limit(&self) -> usize {
        VALUE_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_runner_that_leaves_is_not_known_any_more() {
        let store = MemoryStore::new();
        let runner = Uuid::new_v4();
        assert!(store.beat(runner).await.unwrap().is_none());
        store.register(runner, "one", &[]).await.unwrap();
        assert!(store.beat(runner).await.unwrap().is_some());
        store.leave(runner).await.unwrap();
        assert!(store.beat(runner).await.unwrap().is_none());
    }
}
