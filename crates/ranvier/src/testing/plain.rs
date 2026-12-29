//! A store that keeps nothing but texts, by a name for each: what a file, or a
//! store of keys and values, could keep. It has no transactions for steps. It is
//! here to show that the trait is enough to write one, and what that takes. It
//! wants to be short, not fast.

use crate::alive::Sign;
use crate::caller::Actor;
use crate::codec::Codec;
use crate::json::Json;
use crate::look::{Filter, Summary};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Request, Row, Started, Time};
use crate::mode::{Mode, Setting};
use crate::schedule::{Advance, Entry, Rule};
use crate::store::backend::Backend;
use crate::store::{
    Appended, Beat, Beside, Call, Change, Changed, Changes, Ended, Head, Loaded, Positions, Result,
    Rules, StoreError, Stranger, Troubled,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct PlainStore {
    /// `execution/…`, `plan/…`, `runner/…`, `schedule/…` and `setting`.
    texts: Arc<Mutex<Texts>>,
    /// Executions that are being claimed: a lease, or a lock of a file.
    held: Arc<Mutex<Vec<String>>>,
    changes: broadcast::Sender<Changed>,
    began: Instant,
    rules: Rules,
}

#[derive(Clone, Default)]
struct Texts(BTreeMap<String, String>);

#[derive(Serialize, Deserialize)]
struct Execution {
    id: String,
    revision: u64,
    workflow: String,
    phase: crate::Phase,
    step: Option<String>,
    reason: Option<String>,
    stands: bool,
    wake_at: Option<Time>,
    owner: Option<String>,
    plan: String,
    positions: Positions,
    /// The write, the time, the kind and the body.
    records: Vec<(String, Time, String, Json)>,
    updated: Time,
    ended: Option<Time>,
    trouble: u64,
    troubled: Option<Time>,
    told: u64,
}

#[derive(Serialize, Deserialize)]
struct Offered {
    plan: Plan,
    first: Time,
    at: usize,
}

#[derive(Serialize, Deserialize)]
struct Seen {
    name: String,
    at: Time,
    plans: Vec<String>,
    schedules: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Timed {
    name: String,
    workflow: String,
    rule: Rule,
    fingerprint: String,
    next: Option<Time>,
    held: bool,
    by: Option<Actor>,
    reason: Option<String>,
    last: Option<String>,
    skipped: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Mood {
    mode: Mode,
    by: Option<Actor>,
    reason: Option<String>,
    at: Option<i64>,
    requires_encryption: bool,
    offers: usize,
}

pub(crate) struct Hold(PlainStore, String);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.held.lock().unwrap().retain(|id| *id != self.1);
    }
}

impl Texts {
    fn get<T: DeserializeOwned>(&self, kind: &str, name: &str) -> Option<T> {
        let text = self.0.get(&format!("{kind}/{name}"))?;
        Some(serde_json::from_str(text).unwrap())
    }

    fn put<T: Serialize>(&mut self, kind: &str, name: &str, value: &T) {
        let text = serde_json::to_string(value).unwrap();
        self.0.insert(format!("{kind}/{name}"), text);
    }

    fn all<T: DeserializeOwned>(&self, kind: &str) -> Vec<(String, T)> {
        let kind = format!("{kind}/");
        let all = self.0.iter();
        all.filter_map(|(name, text)| Some((name.strip_prefix(&kind)?, text)))
            .map(|(name, text)| (name.to_owned(), serde_json::from_str(text).unwrap()))
            .collect()
    }

    fn execution(&self, id: &str) -> Option<Execution> {
        self.get("execution", id)
    }

    fn executions(&self) -> impl Iterator<Item = Execution> {
        let mut all = self.all::<Execution>("execution");
        all.sort_by(|(one, _), (other, _)| one.cmp(other));
        all.into_iter().map(|(_, execution)| execution)
    }

    fn mood(&self) -> Mood {
        self.get("setting", "").unwrap_or_default()
    }

    fn offer(&mut self, plan: &Plan, now: Time) {
        let name = plan.fingerprint();
        if self.0.contains_key(&format!("plan/{name}")) {
            return;
        }
        let mut mood = self.mood();
        mood.offers += 1;
        self.put("setting", "", &mood);
        let offered = Offered {
            plan: plan.clone(),
            first: now,
            at: mood.offers,
        };
        self.put("plan", &name, &offered);
    }

    fn is_alive(&self, runner: &str, now: Time, dead_after: Duration) -> bool {
        let seen: Option<Seen> = self.get("runner", runner);
        seen.is_some_and(|seen| now < seen.at.after(dead_after))
    }

    fn fits(&self, advance: &Advance) -> bool {
        let entry: Option<Timed> = self.get("schedule", &advance.name);
        match (entry, &advance.before) {
            (None, None) => true,
            (Some(entry), Some((fingerprint, next))) => {
                !entry.held && entry.fingerprint == *fingerprint && entry.next == *next
            }
            _ => false,
        }
    }

    fn advance(&mut self, advance: &Advance) {
        let before: Option<Timed> = self.get("schedule", &advance.name);
        let (last, skipped, by) = before.map_or((None, 0, None), |entry| {
            (entry.last, entry.skipped, entry.by)
        });
        let entry = Timed {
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
        };
        self.put("schedule", &advance.name, &entry);
    }

    /// Writes a change that fits.
    fn write(&mut self, change: &Change, now: Time) {
        let id = &change.id;
        let before = self.execution(id);
        if let Some(birth) = &change.birth {
            self.offer(&birth.plan, now);
        }
        let mut execution = before.unwrap_or_else(|| Execution {
            id: id.clone(),
            revision: 0,
            workflow: change.birth.as_ref().unwrap().plan.name.clone(),
            phase: change.head.phase,
            step: None,
            reason: None,
            stands: false,
            wake_at: None,
            owner: None,
            plan: String::new(),
            positions: Positions::new(),
            records: Vec::new(),
            updated: now,
            ended: None,
            trouble: 0,
            troubled: None,
            told: 0,
        });
        let head = change.head.clone();
        execution.phase = head.phase;
        execution.step = head.step;
        execution.reason = head.reason;
        execution.stands = head.stands;
        execution.wake_at = head.wake_at;
        execution.owner = head.owner.map(|owner| owner.to_string());
        execution.plan = head.plan;
        execution.positions = head.positions;
        if head.phase.has_ended() {
            execution.ended.get_or_insert(now);
        }
        if change.troubles {
            execution.trouble += 1;
            execution.troubled = Some(now);
        }
        execution.goes_on(now, change.write, &change.records);
        self.put("execution", id, &execution);
    }

    /// Something new for one that has not ended; its new revision.
    fn touch(&mut self, id: &str, now: Time, write: Uuid, records: &[Record]) -> Option<u64> {
        let mut execution = self.execution(id).filter(|it| it.ended.is_none())?;
        execution.wake_at = Some(Time::AT_ONCE);
        execution.stands = false;
        execution.goes_on(now, write, records);
        self.put("execution", id, &execution);
        Some(execution.revision)
    }
}

impl Execution {
    fn goes_on(&mut self, now: Time, write: Uuid, records: &[Record]) {
        self.revision += 1;
        self.updated = now;
        let rows = records.iter().map(|record| record.row().unwrap());
        let write = write.to_string();
        let rows = rows.map(|row| (write.clone(), now, row.kind, row.body));
        self.records.extend(rows);
    }

    fn record(&self, index: usize) -> Record {
        let (_, _, kind, body) = &self.records[index];
        let row = Row {
            kind: kind.clone(),
            body: body.clone(),
        };
        Record::from_row(&row).unwrap_or_else(|error| Record::Unread(error.to_string()))
    }

    fn started(&self) -> Started {
        match self.record(0) {
            Record::Started(started) => started,
            other => panic!("{other:?}"),
        }
    }

    fn is_late(&self) -> bool {
        self.records.iter().any(|(_, _, kind, _)| kind == "late")
    }

    fn loaded(self) -> Loaded {
        Loaded {
            records: (0..self.records.len()).map(|at| self.record(at)).collect(),
            times: (self.records[0].1, self.updated, self.ended),
            id: self.id,
            revision: self.revision,
            workflow: self.workflow,
            head: Head {
                phase: self.phase,
                step: self.step,
                reason: self.reason,
                stands: self.stands,
                wake_at: self.wake_at,
                owner: self.owner.map(|owner| owner.parse().unwrap()),
                plan: self.plan,
                positions: self.positions,
            },
            seal: None,
        }
    }
}

impl PlainStore {
    pub(crate) fn new() -> Self {
        Self {
            texts: Arc::default(),
            held: Arc::default(),
            changes: broadcast::channel(1024).0,
            began: Instant::now(),
            rules: Rules::default(),
        }
    }

    pub(crate) fn codec(mut self, codec: impl Codec) -> Self {
        self.rules.codec = Some(Arc::new(codec));
        self
    }

    pub(crate) fn count(&self) -> usize {
        self.texts().executions().count()
    }

    fn texts(&self) -> MutexGuard<'_, Texts> {
        self.texts.lock().unwrap()
    }

    fn now(&self) -> Time {
        Time(1_800_000_000_000).after(self.began.elapsed())
    }

    fn hold(&self, id: &str) -> Hold {
        self.held.lock().unwrap().push(id.to_owned());
        Hold(self.clone(), id.to_owned())
    }

    /// What has something to do and belongs to nobody who lives, unless the
    /// store is stopped, or the one who asks is not known.
    fn free(
        &self,
        texts: &Texts,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> (Vec<String>, Vec<Execution>) {
        let now = self.now();
        let seen: Option<Seen> = texts.get("runner", &runner.to_string());
        let seen = seen.filter(|_| texts.mood().mode != Mode::Stopped);
        let Some(seen) = seen else {
            return (Vec::new(), Vec::new());
        };
        let held = self.held.lock().unwrap();
        let is_free = |execution: &Execution| match &execution.owner {
            None => execution.wake_at.is_some_and(|time| time <= now),
            Some(owner) => !texts.is_alive(owner, now, dead_after),
        };
        let all = texts.executions().filter(|execution| {
            is_free(execution)
                && execution.ended.is_none()
                && !held.contains(&execution.id)
                && !except.contains(&execution.id)
        });
        (seen.plans, all.collect())
    }
}

impl Backend for PlainStore {
    type Hold = Hold;
    type Lent = Infallible;

    async fn append(&self, hold: Option<Hold>, change: &Change) -> Result<Appended<Hold>> {
        let now = self.now();
        let mut texts = self.texts();
        let revision = |id: &str| texts.execution(id).map_or(0, |it| it.revision);
        if revision(&change.id) != change.expect {
            return Ok(Appended::Changed(hold));
        }
        let mood = texts.mood();
        match &change.birth {
            None if change.expect == 0 => return Ok(Appended::Changed(hold)),
            Some(birth) if !birth.belongs && mood.mode != Mode::Open => {
                return Ok(Appended::NotAccepting);
            }
            _ => {}
        }
        if let Some(Record::Started(started)) = change.records.first()
            && mood.requires_encryption
            && started.sealed_by.is_none()
            && started.parent.is_none()
        {
            return Ok(Appended::NotSealed);
        }
        for beside in &change.beside {
            let fits = match beside {
                Beside::Start(child) if revision(&child.id) != 0 => {
                    return Err(StoreError::Corrupt("a child is there already".into()));
                }
                Beside::Note(note) => revision(&note.id) == note.expect,
                Beside::Told { id, number } => {
                    texts.execution(id).is_some_and(|it| it.told < *number)
                }
                Beside::Advance(advance) => texts.fits(advance),
                Beside::Start(_) | Beside::Cancel { .. } => true,
            };
            if !fits {
                return Ok(Appended::Changed(hold));
            }
        }

        let mut told = vec![(change.id.clone(), change.expect + 1, change.calls)];
        let mut tell = |id: &str, revision| told.push((id.to_owned(), revision, Call::Runners));
        for beside in &change.beside {
            match beside {
                Beside::Start(other) | Beside::Note(other) => {
                    texts.write(other, now);
                    tell(&other.id, other.expect + 1);
                }
                Beside::Cancel { id, by } => {
                    let record = Record::Requested {
                        what: Request::Cancel,
                        by: by.clone(),
                    };
                    if let Some(revision) = texts.touch(id, now, change.write, &[record]) {
                        tell(id, revision);
                    }
                }
                Beside::Told { id, number } => {
                    let mut execution = texts.execution(id).unwrap();
                    execution.told = *number;
                    texts.put("execution", id, &execution);
                }
                Beside::Advance(advance) => texts.advance(advance),
            }
        }
        texts.write(change, now);
        if let Some(parent) = &change.wakes
            && let Some(revision) = texts.touch(parent, now, change.write, &[])
        {
            tell(parent, revision);
        }
        drop(texts);
        drop(hold);
        for (id, revision, calls) in told {
            _ = self.changes.send(Changed::One {
                id: id.into(),
                revision,
                calls,
            });
        }
        Ok(Appended::Written)
    }

    async fn is_written(&self, id: &str, write: Uuid) -> Result<bool> {
        let (write, execution) = (write.to_string(), self.texts().execution(id));
        Ok(execution.is_some_and(|it| it.records.iter().any(|(by, ..)| *by == write)))
    }

    async fn load(&self, _: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>> {
        Ok(self.texts().execution(id).map(Execution::loaded))
    }

    async fn ends(&self, _: Option<&mut Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        let texts = self.texts();
        let end = |id: &String| {
            let execution = texts.execution(id)?;
            let mut kinds = execution.records.iter().map(|(_, _, kind, _)| kind);
            let number = kinds.position(|kind| kind == "ended")?;
            Some(Ended {
                id: id.clone(),
                key: execution.started().key,
                number: number as u64 + 1,
                record: execution.record(number),
            })
        };
        Ok(ids.iter().filter_map(end).collect())
    }

    async fn plan(&self, _: Option<&mut Hold>, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        let offered: Option<Offered> = self.texts().get("plan", fingerprint);
        Ok(offered.map(|offered| Arc::new(offered.plan)))
    }

    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        let mut texts = self.texts();
        for plan in plans {
            texts.offer(plan, self.now());
        }
        let seen = Seen {
            name: name.to_owned(),
            at: self.now(),
            plans: plans.iter().map(|plan| plan.fingerprint()).collect(),
            schedules: schedules.to_vec(),
        };
        texts.put("runner", &runner.to_string(), &seen);
        Ok(())
    }

    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        let (runner, now, mut texts) = (runner.to_string(), self.now(), self.texts());
        let Some(mut seen) = texts.get::<Seen>("runner", &runner) else {
            return Ok(None);
        };
        seen.at = now;
        texts.put("runner", &runner, &seen);
        let all = texts.executions();
        let owned = all.filter(|it| it.owner.as_ref() == Some(&runner));
        Ok(Some(Beat {
            now,
            owned: owned.map(|it| (it.id, it.revision)).collect(),
            mode: texts.mood().mode,
        }))
    }

    async fn leave(&self, runner: Uuid) -> Result<()> {
        self.texts().0.remove(&format!("runner/{runner}"));
        Ok(())
    }

    async fn claim(
        &self,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, Hold)>> {
        let texts = self.texts();
        let (plans, free) = self.free(&texts, runner, dead_after, except);
        let own = free.into_iter().filter(|it| plans.contains(&it.plan));
        Ok(own.min_by_key(|it| it.wake_at).map(|execution| {
            let hold = self.hold(&execution.id);
            (execution.loaded(), hold)
        }))
    }

    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead_after: Duration,
        ignored_for: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<Hold>>> {
        let (texts, now) = (self.texts(), self.now());
        let (own, free) = self.free(&texts, runner, dead_after, except);
        let runners = texts.all::<Seen>("runner").into_iter();
        let living = runners.filter(|(id, _)| texts.is_alive(id, now, dead_after));
        let theirs: Vec<_> = living.flat_map(|(_, seen)| seen.plans).collect();
        let offered = |plan: &String| texts.get::<Offered>("plan", plan);
        for execution in free {
            let known = own.iter().filter_map(offered);
            let known = known.filter(|it| it.plan.name == execution.workflow);
            let (Some(own), Some(its)) = (known.map(|it| it.at).max(), offered(&execution.plan))
            else {
                continue;
            };
            let is_later = own > its.at;
            let due = execution.wake_at.map(|time| time.after(ignored_for) <= now);
            let is_ignored = due != Some(false) && execution.updated.after(ignored_for) <= now;
            if !theirs.contains(&execution.plan) && (is_later || is_ignored) {
                let hold = self.hold(&execution.id);
                return Ok(Some(Stranger {
                    loaded: execution.loaded(),
                    hold,
                    is_later,
                }));
            }
        }
        Ok(None)
    }

    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        let mut texts = self.texts();
        texts.0.remove(&format!("plan/{}", plan.fingerprint()));
        texts.offer(plan, self.now());
        Ok(())
    }

    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        let texts = self.texts();
        let at = |plan| texts.get::<Offered>("plan", plan).map(|it| it.at);
        Ok(at(fingerprint).is_none_or(|own| at(than).is_none_or(|other| own > other)))
    }

    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        let now = self.now();
        let texts = self.texts();
        let all = texts.executions().map(|it| Summary::of(&it.loaded()));
        let is = |own: &Option<String>, its: &Option<String>| own.is_none() || own == its;
        let is_meant = |it: &Summary| {
            it.id > filter.after
                && is(&filter.workflow, &Some(it.workflow.clone()))
                && is(&filter.tenant, &it.tenant)
                && is(&tenant.map(ToOwned::to_owned), &it.tenant)
                && is(&filter.parent, &it.parent)
                && filter.state.is_none_or(|state| state == it.state)
                && !(filter.unfinished && it.state.has_ended())
                && filter
                    .unchanged_for
                    .is_none_or(|quiet| Time(it.updated_at).after(quiet) <= now)
        };
        Ok(all.filter(is_meant).take(filter.limit).collect())
    }

    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        let execution = self.texts().execution(id);
        let records = execution.map(|it| it.records).unwrap_or_default();
        Ok(records.into_iter().map(|(_, at, ..)| at.0).collect())
    }

    async fn mode(&self) -> Result<Setting> {
        let mood = self.texts().mood();
        Ok(Setting {
            mode: mood.mode,
            by: mood.by,
            reason: mood.reason,
            at: mood.at,
            requires_encryption: mood.requires_encryption,
        })
    }

    async fn set_mode(&self, mode: Mode, by: &Actor, reason: &str) -> Result<bool> {
        let mut texts = self.texts();
        let mood = Mood {
            mode,
            by: Some(by.clone()),
            reason: Some(reason.to_owned()),
            at: Some(self.now().0),
            ..texts.mood()
        };
        texts.put("setting", "", &mood);
        _ = self.changes.send(Changed::Anything);
        Ok(true)
    }

    async fn require_encryption(&self) -> Result<bool> {
        let mut texts = self.texts();
        let mood = Mood {
            requires_encryption: true,
            ..texts.mood()
        };
        texts.put("setting", "", &mood);
        Ok(true)
    }

    async fn troubled(&self, workflow: &str, after: &str) -> Result<Vec<Troubled>> {
        let texts = self.texts();
        let plans = texts.all::<Offered>("plan").into_iter();
        let own = plans.filter(|(_, it)| it.plan.name == workflow);
        let Some(first) = own.map(|(_, it)| it.first).min() else {
            return Ok(Vec::new());
        };
        let all = texts.executions().filter(|it| {
            it.id.as_str() > after && it.trouble > it.told && it.troubled >= Some(first)
        });
        let of = |it: Execution| Troubled {
            id: it.id,
            number: it.trouble,
        };
        Ok(all.map(of).collect())
    }

    async fn purge(
        &self,
        workflow: &str,
        older_than: Duration,
        tenant: Option<&str>,
        after: &str,
    ) -> Result<Option<(String, u64)>> {
        let (mut texts, now) = (self.texts(), self.now());
        let all: Vec<_> = texts.executions().collect();
        let parents: BTreeMap<_, _> = all
            .iter()
            .map(|it| (it.id.as_str(), it.started().parent))
            .collect();
        let is_root = |it: &&Execution| {
            it.id.as_str() > after
                && it.workflow == workflow
                && it.ended.is_some_and(|at| at.after(older_than) < now)
                && (tenant.is_none() || it.started().caller.tenant.as_deref() == tenant)
                && parents[it.id.as_str()]
                    .as_ref()
                    .is_none_or(|id| !parents.contains_key(id.as_str()))
        };
        let Some(root) = all.iter().find(is_root) else {
            return Ok(None);
        };
        let root = root.id.clone();
        let mut tree = vec![root.clone()];
        let mut seen = 0;
        while let Some(id) = tree.get(seen).cloned() {
            let children = parents.iter().filter(|(_, its)| its.as_ref() == Some(&id));
            tree.extend(children.map(|(id, _)| (*id).to_owned()));
            seen += 1;
        }
        let stays = |it: &Execution| it.is_late() || it.ended.is_none();
        if all.iter().any(|it| tree.contains(&it.id) && stays(it)) {
            return Ok(Some((root, 0)));
        }
        for id in &tree {
            texts.0.remove(&format!("execution/{id}"));
        }
        Ok(Some((root, tree.len() as u64)))
    }

    async fn runners(&self, dead_after: Duration) -> Result<Vec<Sign>> {
        let (texts, now) = (self.texts(), self.now());
        let runners = texts.all::<Seen>("runner").into_iter();
        let living = runners.filter(|(id, _)| texts.is_alive(id, now, dead_after));
        let mut living: Vec<_> = living
            .map(|(_, seen)| Sign {
                name: seen.name,
                seen_at: seen.at.0,
                plans: seen.plans,
            })
            .collect();
        living.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(living)
    }

    async fn schedules(&self, dead_after: Duration) -> Result<Vec<Entry>> {
        let (texts, now) = (self.texts(), self.now());
        let runners = texts.all::<Seen>("runner").into_iter();
        let living = runners.filter(|(id, _)| texts.is_alive(id, now, dead_after));
        let rules: Vec<_> = living.flat_map(|(_, seen)| seen.schedules).collect();
        let entry = |(_, it): (String, Timed)| Entry {
            has_runner: rules.contains(&it.fingerprint),
            is_running: it.last.as_ref().is_some_and(|last| {
                texts
                    .execution(last)
                    .is_some_and(|last| last.ended.is_none())
            }),
            name: it.name,
            workflow: it.workflow,
            rule: it.rule,
            fingerprint: it.fingerprint,
            next: it.next,
            held: it.held,
            by: it.by,
            reason: it.reason,
            last: it.last,
            skipped: it.skipped,
        };
        let all = texts.all::<Timed>("schedule").into_iter();
        Ok(all.map(entry).collect())
    }

    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
        let mut texts = self.texts();
        let fits = texts.fits(advance);
        if fits {
            texts.advance(advance);
        }
        Ok(fits)
    }

    async fn hold_schedule(&self, name: &str, by: &Actor, reason: Option<&str>) -> Result<bool> {
        let mut texts = self.texts();
        let Some(mut entry) = texts.get::<Timed>("schedule", name) else {
            return Ok(false);
        };
        if entry.held && reason.is_none() {
            entry.next = None;
        }
        entry.held = reason.is_some();
        entry.by = Some(by.clone());
        entry.reason = reason.map(ToOwned::to_owned);
        texts.put("schedule", name, &entry);
        _ = self.changes.send(Changed::Anything);
        Ok(true)
    }

    async fn delete_schedule(&self, name: &str, dead_after: Duration) -> Result<bool> {
        let entries = self.schedules(dead_after).await?;
        let is_gone = entries.iter().any(|it| it.name == name && !it.has_runner);
        if is_gone {
            self.texts().0.remove(&format!("schedule/{name}"));
        }
        Ok(is_gone)
    }

    fn changes(&self) -> Changes {
        self.changes.subscribe()
    }

    fn rules(&self) -> &Rules {
        &self.rules
    }
}
