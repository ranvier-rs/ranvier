//! Journals in the memory of the process, for tests and trying things out.

use super::backend::Backend;
use super::{
    Appended, Beat, Beside, Birth, Call, Change, Changed, Changes, Ended, Head, Loaded, PAGE,
    Result, Rules, StoreError, Stranger, Troubled,
};
use crate::alive::Sign;
use crate::caller::Actor;
use crate::codec::Codec;
use crate::look::{Filter, Summary};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Request, Started, Time};
use crate::mode::{Mode, Setting};
use crate::schedule::{Advance, Entry};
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
    rules: Rules,
}

struct Inner {
    /// Its clock follows that of the runtime, which a test can move.
    began: (Time, Instant),
    executions: BTreeMap<String, Execution>,
    plans: HashMap<String, Offered>,
    /// How often a definition was offered.
    offers: u64,
    runners: HashMap<Uuid, Seen>,
    schedules: BTreeMap<String, Entry>,
    /// Executions that are being claimed.
    held: Vec<String>,
    setting: Setting,
}

struct Execution {
    revision: u64,
    workflow: String,
    head: Head,
    records: Vec<(Uuid, Time, Record)>,
    updated: Time,
    ended: Option<Time>,
    late: bool,
    /// How often there was trouble, and up to which one somebody was told.
    trouble: u64,
    troubled: Option<Time>,
    told: u64,
}

struct Offered {
    plan: Arc<Plan>,
    /// When it was offered for the first time.
    first: Time,
    /// Which offer it was.
    at: u64,
}

struct Seen {
    name: String,
    at: Instant,
    plans: Vec<String>,
    schedules: Vec<String>,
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
        let inner = Inner {
            began: (Time(since.as_millis() as i64), Instant::now()),
            executions: BTreeMap::new(),
            plans: HashMap::new(),
            offers: 0,
            runners: HashMap::new(),
            schedules: BTreeMap::new(),
            held: Vec::new(),
            setting: Setting::default(),
        };
        Self {
            inner: Arc::new(Mutex::new(inner)),
            changes: broadcast::channel(1024).0,
            rules: Rules::default(),
        }
    }

    /// See `PgStore::codec`.
    #[must_use]
    pub fn codec(mut self, codec: impl Codec) -> Self {
        self.rules.codec = Some(Arc::new(codec));
        self
    }

    /// See `PgStore::tenant_required`.
    #[must_use]
    pub fn tenant_required(mut self) -> Self {
        self.rules.by_tenant = true;
        self
    }

    /// The same store with another time: from now on it goes on from this one, in
    /// milliseconds since 1970. For schedules, and for whatever depends on a
    /// date.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn at(self, time: i64) -> Self {
        self.lock().began = (Time(time), Instant::now());
        self
    }

    /// How many executions there are.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        self.lock().executions.len()
    }

    /// The clock goes on by this much at once. What waits for a time that is over
    /// then goes on; what begins to wait later waits from then on. See
    /// [`to_the_end`](crate::testing::to_the_end), which does this by itself.
    #[cfg(any(test, feature = "testing"))]
    pub fn skip(&self, time: Duration) {
        let now = self.lock().now();
        self.skip_to(now.after(time).0);
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    fn now(&self) -> Time {
        self.began.0.after(self.began.1.elapsed())
    }

    /// Makes a definition known, unless it is.
    fn offer(&mut self, plan: &Arc<Plan>) {
        self.offers += 1;
        let (at, first) = (self.offers, self.now());
        let known = self.plans.entry(plan.fingerprint());
        known.or_insert_with(|| Offered {
            plan: plan.clone(),
            first,
            at,
        });
    }

    /// Whether a schedule is as it was, and nobody holds it.
    fn fits(&self, advance: &Advance) -> bool {
        match (self.schedules.get(&advance.name), &advance.before) {
            (None, None) => true,
            (Some(entry), Some((fingerprint, next))) => {
                !entry.held && entry.fingerprint == *fingerprint && entry.next == *next
            }
            _ => false,
        }
    }

    fn set_schedule(&mut self, advance: &Advance) {
        let before = self.schedules.remove(&advance.name);
        let (last, skipped, by) = before.map_or((None, 0, None), |entry| {
            (entry.last, entry.skipped, entry.by)
        });
        let entry = Entry {
            name: advance.name.clone(),
            workflow: advance.workflow.clone(),
            rule: advance.rule.clone(),
            fingerprint: advance.fingerprint.clone(),
            next: Some(advance.next),
            held: false,
            by,
            reason: None,
            last: advance.last.clone().or(last),
            skipped: skipped + u64::from(advance.skips),
            has_runner: false,
            is_running: false,
        };
        self.schedules.insert(advance.name.clone(), entry);
    }

    fn has_runner(&self, schedule: &Entry, dead_after: Duration) -> bool {
        self.runners.values().any(|seen| {
            seen.at.elapsed() < dead_after && seen.schedules.contains(&schedule.fingerprint)
        })
    }

    fn is_alive(&self, runner: &Uuid, dead_after: Duration) -> bool {
        let seen = self.runners.get(runner);
        seen.is_some_and(|seen| seen.at.elapsed() < dead_after)
    }

    /// Whether an execution can be claimed: it has something to do and belongs
    /// to nobody who lives.
    fn is_free(&self, id: &String, head: &Head, now: Time, dead_after: Duration) -> bool {
        let is_free = match &head.owner {
            None => head.wake_at.is_some_and(|time| time <= now),
            Some(owner) => !self.is_alive(owner, dead_after),
        };
        is_free && !head.phase.has_ended() && !self.held.contains(id)
    }

    /// Writes a change that fits; the new revision.
    fn write(&mut self, change: &Change) -> u64 {
        if let Some(Birth { plan, .. }) = &change.birth {
            self.offer(plan);
        }
        let now = self.now();
        let execution = self.executions.entry(change.id.clone());
        let execution = execution.or_insert_with(|| Execution {
            revision: 0,
            workflow: change
                .birth
                .as_ref()
                .map_or_else(String::new, |birth| birth.plan.name.clone()),
            head: change.head.clone(),
            records: Vec::new(),
            updated: now,
            ended: None,
            late: false,
            trouble: 0,
            troubled: None,
            told: 0,
        });
        execution.revision += 1;
        execution.updated = now;
        execution.head = change.head.clone();
        if change.head.phase.has_ended() {
            execution.ended.get_or_insert(now);
        }
        if change.troubles {
            execution.trouble += 1;
            execution.troubled = Some(now);
        }
        let is_late = |record: &Record| matches!(record, Record::Late { .. });
        execution.late |= change.records.iter().any(is_late);
        let records = change.records.iter().cloned();
        let records = records.map(|record| (change.write, now, record));
        execution.records.extend(records);
        execution.revision
    }

    /// Something new for an execution that has not ended; its new revision.
    fn touch(&mut self, id: &str, record: Option<(Uuid, Record)>) -> Option<u64> {
        let now = self.now();
        let execution = self.executions.get_mut(id)?;
        if execution.head.phase.has_ended() {
            return None;
        }
        execution.revision += 1;
        execution.updated = now;
        execution.head.wake_at = Some(Time::AT_ONCE);
        execution.head.stands = false;
        let record = record.map(|(write, record)| (write, now, record));
        execution.records.extend(record);
        Some(execution.revision)
    }

    fn children(&self, id: &str) -> impl Iterator<Item = &String> {
        let is_child = move |execution: &Execution| execution.parent() == Some(id);
        let all = self.executions.iter();
        all.filter(move |(_, execution)| is_child(execution))
            .map(|(id, _)| id)
    }
}

impl Execution {
    fn started(&self) -> Option<&Started> {
        match self.records.first() {
            Some((_, _, Record::Started(started))) => Some(started),
            _ => None,
        }
    }

    fn parent(&self) -> Option<&str> {
        self.started()?.parent.as_deref()
    }

    fn loaded(&self, id: &str) -> Loaded {
        Loaded {
            id: id.to_owned(),
            revision: self.revision,
            workflow: self.workflow.clone(),
            head: self.head.clone(),
            records: self
                .records
                .iter()
                .map(|(_, _, record)| record.clone())
                .collect(),
            seal: None,
            times: (self.records[0].1, self.updated, self.ended),
        }
    }
}

impl Backend for MemoryStore {
    type Hold = Hold;

    type Lent = Infallible;

    async fn append(&self, hold: Option<Hold>, change: &Change) -> Result<Appended<Hold>> {
        let mut inner = self.lock();
        let revision = inner
            .executions
            .get(&change.id)
            .map_or(0, |execution| execution.revision);
        if revision != change.expect || (revision == 0 && change.birth.is_none()) {
            return Ok(Appended::Changed(hold));
        }
        let is_new = change.birth.as_ref().is_some_and(|birth| !birth.belongs);
        if is_new && inner.setting.mode != Mode::Open {
            return Ok(Appended::NotAccepting);
        }
        let is_open = |started: &Started| started.sealed_by.is_none() && started.parent.is_none();
        if let Some(Record::Started(started)) = change.records.first()
            && inner.setting.requires_encryption
            && is_open(started)
        {
            return Ok(Appended::NotSealed);
        }
        let is_told = |beside: &Beside| match beside {
            Beside::Told { id, number } => {
                let execution = inner.executions.get(id);
                execution.is_none_or(|execution| execution.told >= *number)
            }
            Beside::Advance(advance) => !inner.fits(advance),
            Beside::Note(note) => {
                let execution = inner.executions.get(&note.id);
                execution.is_none_or(|execution| execution.revision != note.expect)
            }
            _ => false,
        };
        if change.beside.iter().any(is_told) {
            return Ok(Appended::Changed(hold));
        }
        let is_taken = |beside: &Beside| match beside {
            Beside::Start(child) => inner.executions.contains_key(&child.id),
            _ => false,
        };
        if change.beside.iter().any(is_taken) {
            return Err(StoreError::Corrupt("a child is there already".into()));
        }
        let mut written = Vec::new();
        for beside in &change.beside {
            let revision = match beside {
                Beside::Start(child) | Beside::Note(child) => Some((&child.id, inner.write(child))),
                Beside::Cancel { id, by } => {
                    let record = Record::Requested {
                        what: Request::Cancel,
                        by: by.clone(),
                    };
                    let record = Some((change.write, record));
                    inner.touch(id, record).map(|revision| (id, revision))
                }
                Beside::Told { id, number } => {
                    if let Some(execution) = inner.executions.get_mut(id) {
                        execution.told = *number;
                    }
                    None
                }
                Beside::Advance(advance) => {
                    inner.set_schedule(advance);
                    None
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
        Ok(execution
            .is_some_and(|execution| execution.records.iter().any(|(by, _, _)| *by == write)))
    }

    async fn load(&self, _: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>> {
        Ok(self
            .lock()
            .executions
            .get(id)
            .map(|execution| execution.loaded(id)))
    }

    async fn ends(&self, _: Option<&mut Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        let inner = self.lock();
        let end = |id: &String| {
            let execution = inner.executions.get(id)?;
            let is_end = |(_, _, record): &(Uuid, Time, Record)| matches!(record, Record::Ended(_));
            let number = execution.records.iter().position(is_end)?;
            Some(Ended {
                id: id.clone(),
                key: execution.started()?.key.clone(),
                number: number as u64 + 1,
                record: execution.records[number].2.clone(),
            })
        };
        Ok(ids.iter().filter_map(end).collect())
    }

    async fn plan(&self, _: Option<&mut Hold>, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        let inner = self.lock();
        let offered = inner.plans.get(fingerprint);
        Ok(offered.map(|offered| offered.plan.clone()))
    }

    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        let mut inner = self.lock();
        let mut names = Vec::new();
        for plan in plans {
            inner.offer(plan);
            names.push(plan.fingerprint());
        }
        inner.runners.insert(
            runner,
            Seen {
                name: name.to_owned(),
                at: Instant::now(),
                plans: names,
                schedules: schedules.to_vec(),
            },
        );
        Ok(())
    }

    async fn runners(&self, dead_after: Duration) -> Result<Vec<Sign>> {
        let inner = self.lock();
        let sign = |seen: &Seen| Sign {
            name: seen.name.clone(),
            seen_at: inner.began.0.after(seen.at - inner.began.1).0,
            plans: seen.plans.clone(),
        };
        let alive = inner.runners.values();
        let alive = alive.filter(|seen| seen.at.elapsed() < dead_after);
        let mut alive: Vec<_> = alive.map(sign).collect();
        alive.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(alive)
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
            now: inner.now(),
            owned,
            mode: inner.setting.mode,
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
        let mut inner = self.lock();
        let now = inner.now();
        if inner.setting.mode == Mode::Stopped {
            return Ok(None);
        }
        let Some(seen) = inner.runners.get(&runner) else {
            return Ok(None);
        };
        let waits = |(id, execution): &(&String, &Execution)| {
            let head = &execution.head;
            inner.is_free(id, head, now, dead_after)
                && seen.plans.contains(&head.plan)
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

    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead_after: Duration,
        ignored_for: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<Hold>>> {
        let mut inner = self.lock();
        let now = inner.now();
        if inner.setting.mode == Mode::Stopped {
            return Ok(None);
        }
        let Some(seen) = inner.runners.get(&runner) else {
            return Ok(None);
        };
        let has = |(id, seen): (&Uuid, &Seen), plan| {
            seen.plans.contains(plan) && inner.is_alive(id, dead_after)
        };
        let found = inner.executions.iter().find_map(|(id, execution)| {
            let head = &execution.head;
            if !inner.is_free(id, head, now, dead_after)
                || except.contains(id)
                || inner.runners.iter().any(|runner| has(runner, &head.plan))
            {
                return None;
            }
            let own = seen.plans.iter().filter_map(|plan| inner.plans.get(plan));
            let own = own.filter(|own| own.plan.name == execution.workflow);
            let is_later = own.max_by_key(|own| own.at)?.at > inner.plans.get(&head.plan)?.at;
            let due = head.wake_at.map(|time| time.after(ignored_for) <= now);
            let is_ignored = due != Some(false) && execution.updated.after(ignored_for) <= now;
            (is_later || is_ignored).then(|| (execution.loaded(id), is_later))
        });
        let Some((loaded, is_later)) = found else {
            return Ok(None);
        };
        let id = loaded.id.clone();
        inner.held.push(id.clone());
        let store = self.clone();
        Ok(Some(Stranger {
            loaded,
            hold: Hold { store, id },
            is_later,
        }))
    }

    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        let mut inner = self.lock();
        inner.plans.remove(&plan.fingerprint());
        inner.offer(plan);
        Ok(())
    }

    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        let inner = self.lock();
        let at = |plan| inner.plans.get(plan).map(|offered| offered.at);
        Ok(at(fingerprint).is_none_or(|own| at(than).is_none_or(|other| own > other)))
    }

    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        let inner = self.lock();
        let is_meant = |(id, execution): &(&String, &Execution)| {
            let its =
                |own: &Option<String>, its: Option<&str>| own.is_none() || own.as_deref() == its;
            let started = execution.started();
            let quiet = filter.unchanged_for;
            id.as_str() > filter.after.as_str()
                && its(&filter.workflow, Some(&execution.workflow))
                && its(&filter.parent, execution.parent())
                && its(
                    &filter.tenant,
                    started.and_then(|it| it.caller.tenant.as_deref()),
                )
                && (tenant.is_none()
                    || started.is_some_and(|it| it.caller.tenant.as_deref() == tenant))
                && filter
                    .state
                    .is_none_or(|state| state == execution.head.phase)
                && (!filter.unfinished || execution.ended.is_none())
                && quiet.is_none_or(|quiet| execution.updated.after(quiet) <= inner.now())
        };
        let found = inner.executions.iter().filter(is_meant).take(filter.limit);
        Ok(found
            .map(|(id, execution)| Summary::of(&execution.loaded(id)))
            .collect())
    }

    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        let inner = self.lock();
        let records = inner.executions.get(id).map(|execution| &execution.records);
        Ok(records
            .into_iter()
            .flatten()
            .map(|(_, at, _)| at.0)
            .collect())
    }

    async fn mode(&self) -> Result<Setting> {
        Ok(self.lock().setting.clone())
    }

    async fn set_mode(&self, mode: Mode, by: &Actor, reason: &str) -> Result<bool> {
        let mut inner = self.lock();
        inner.setting = Setting {
            mode,
            by: Some(by.clone()),
            reason: Some(reason.to_owned()),
            at: Some(inner.now().0),
            ..inner.setting.clone()
        };
        drop(inner);
        _ = self.changes.send(Changed::Anything);
        Ok(true)
    }

    async fn require_encryption(&self) -> Result<bool> {
        self.lock().setting.requires_encryption = true;
        Ok(true)
    }

    async fn troubled(&self, workflow: &str, after: &str) -> Result<Vec<Troubled>> {
        let inner = self.lock();
        let own = inner.plans.values().filter(|own| own.plan.name == workflow);
        let Some(first) = own.map(|own| own.first).min() else {
            return Ok(Vec::new());
        };
        let is_meant = |(id, execution): &(&String, &Execution)| {
            id.as_str() > after
                && execution.trouble > execution.told
                && execution.troubled >= Some(first)
        };
        let found = inner.executions.iter().filter(is_meant).take(PAGE);
        let of = |(id, execution): (&String, &Execution)| Troubled {
            id: id.clone(),
            number: execution.trouble,
        };
        Ok(found.map(of).collect())
    }

    async fn purge(
        &self,
        workflow: &str,
        older_than: Duration,
        tenant: Option<&str>,
        after: &str,
    ) -> Result<Option<(String, u64)>> {
        let mut inner = self.lock();
        let now = inner.now();
        let is_meant = |(id, execution): &(&String, &Execution)| {
            let its = execution
                .started()
                .and_then(|it| it.caller.tenant.as_deref());
            id.as_str() > after
                && execution.workflow == workflow
                && execution.ended.is_some_and(|it| it.after(older_than) < now)
                && (tenant.is_none() || its == tenant)
                && execution
                    .parent()
                    .is_none_or(|id| !inner.executions.contains_key(id))
        };
        let Some(root) = inner.executions.iter().find(is_meant).map(|(id, _)| id) else {
            return Ok(None);
        };
        let mut tree = vec![root.clone()];
        let mut seen = 0;
        while let Some(id) = tree.get(seen) {
            tree.extend(inner.children(id).cloned().collect::<Vec<_>>());
            seen += 1;
        }
        let root = root.clone();
        let stays = |id: &String| {
            let execution = &inner.executions[id];
            execution.late || execution.ended.is_none()
        };
        if tree.iter().any(stays) {
            return Ok(Some((root, 0)));
        }
        for id in &tree {
            inner.executions.remove(id);
        }
        Ok(Some((root, tree.len() as u64)))
    }

    async fn schedules(&self, dead_after: Duration) -> Result<Vec<Entry>> {
        let inner = self.lock();
        let entry = |entry: &Entry| {
            let last = entry.last.as_ref();
            let last = last.and_then(|last| inner.executions.get(last));
            Entry {
                has_runner: inner.has_runner(entry, dead_after),
                is_running: last.is_some_and(|last| last.ended.is_none()),
                ..entry.clone()
            }
        };
        Ok(inner.schedules.values().map(entry).collect())
    }

    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
        let mut inner = self.lock();
        let fits = inner.fits(advance);
        if fits {
            inner.set_schedule(advance);
        }
        Ok(fits)
    }

    async fn hold_schedule(&self, name: &str, by: &Actor, reason: Option<&str>) -> Result<bool> {
        let mut inner = self.lock();
        let Some(entry) = inner.schedules.get_mut(name) else {
            return Ok(false);
        };
        if entry.held && reason.is_none() {
            entry.next = None;
        }
        entry.held = reason.is_some();
        entry.by = Some(by.clone());
        entry.reason = reason.map(ToOwned::to_owned);
        drop(inner);
        _ = self.changes.send(Changed::Anything);
        Ok(true)
    }

    async fn delete_schedule(&self, name: &str, dead_after: Duration) -> Result<bool> {
        let mut inner = self.lock();
        let entry = inner.schedules.get(name);
        let is_gone = entry.is_some_and(|entry| !inner.has_runner(entry, dead_after));
        if is_gone {
            inner.schedules.remove(name);
        }
        Ok(is_gone)
    }

    fn changes(&self) -> Changes {
        self.changes.subscribe()
    }

    fn rules(&self) -> &Rules {
        &self.rules
    }

    #[cfg(any(test, feature = "testing"))]
    fn skip_to(&self, time: i64) {
        let time = Time(time);
        let mut inner = self.lock();
        if time > inner.now() {
            inner.began = (time, Instant::now());
        }
        drop(inner);
        _ = self.changes.send(Changed::Anything);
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
        store.register(runner, "one", &[], &[]).await.unwrap();
        assert!(store.beat(runner).await.unwrap().is_some());
        store.leave(runner).await.unwrap();
        assert!(store.beat(runner).await.unwrap().is_none());
    }
}
