//! Journals in any database that can keep texts by their names.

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
use crate::machine::view::Phase;
use crate::mode::{Mode, Setting};
use crate::schedule::{Advance, Entry};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::convert::Infallible;
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;
use tokio::time::{Instant, timeout_at};
use uuid::Uuid;

/// What is kept, and how. Another version may do it in another way.
const FORMAT: &str = "1";
/// How long one operation may take, all of its tries together.
const LIMIT: Duration = Duration::from_secs(10);
/// How long a runner is remembered that did not say that it leaves.
const FORGOTTEN: Duration = Duration::from_secs(24 * 60 * 60);

/// A database that keeps texts by their names. With one of these, a [`ShelfStore`] keeps
/// journals in it.
///
/// What is asked of its transactions is that nothing changes under one that writes: if another one
/// changes something that it has read, or adds something where it has looked and found nothing,
/// only one of the two can be committed, unless the other one begins after that. The one that
/// cannot fails with a [`conflict`](ShelfError::conflict), and is tried again. A database does that
/// if only one at a time can write, or if a transaction locks all that it reads. Whether
/// yours does what it has to is for [`check_shelf`](crate::testing::check_shelf) to say.
///
/// "Serializable" can be less than that: with `SERIALIZABLE` in PostgreSQL or CockroachDB one can
/// be committed after another one has changed what it has read, as if it had come before. Then
/// an execution could begin after [`set_mode`](crate::Client::set_mode) has returned.
///
/// Names have no spaces and no control characters. They are up to 600 bytes long, and 22 more for
/// each level of child executions below the fourth. A text is JSON, and has all values that an
/// execution goes on with, so it can have several megabytes. A transaction reads and writes in
/// turns, and deletes an execution with all its children and records at once: a database that
/// has a limit for that needs executions that are small enough.
pub trait Shelf: Clone + Send + Sync + 'static {
    /// See [`ShelfTransaction`].
    type Transaction: ShelfTransaction;

    /// Begins a transaction. If it is not for writing it is only dropped and never committed, and
    /// sees one moment all the time.
    fn begin(
        &self,
        for_writing: bool,
    ) -> impl Future<Output = Result<Self::Transaction, ShelfError>> + Send;
}

/// A transaction of a [`Shelf`]. If it is dropped, nothing of it has happened, also if that is in
/// the middle of one of these: whoever waits for it does so for a limited time. It sees what it
/// has written itself.
pub trait ShelfTransaction: Send + 'static {
    /// The text with this name.
    fn get(
        &mut self,
        name: &str,
    ) -> impl Future<Output = Result<Option<String>, ShelfError>> + Send;

    /// The first texts, at most `most`, with a name after `after` and before `before`, without
    /// these two, in the order of the bytes of their names.
    fn range(
        &mut self,
        after: &str,
        before: &str,
        most: usize,
    ) -> impl Future<Output = Result<Vec<(String, String)>, ShelfError>> + Send;

    /// Keeps a text with this name instead of the one that was there, or none.
    fn put(
        &mut self,
        name: &str,
        text: Option<&str>,
    ) -> impl Future<Output = Result<(), ShelfError>> + Send;

    /// Makes it last. If this fails with anything but a conflict, it may have happened.
    fn commit(self) -> impl Future<Output = Result<(), ShelfError>> + Send;
}

/// Why a [`Shelf`] did not do something.
#[derive(Debug)]
pub struct ShelfError(Option<Box<dyn Error + Send + Sync>>);

impl ShelfError {
    /// Another transaction has come into the way, and this one can be tried again.
    pub fn conflict() -> Self {
        Self(None)
    }

    /// Anything else, such as that the database does not answer.
    pub fn other(error: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self(Some(error.into()))
    }

    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn is_conflict(&self) -> bool {
        self.0.is_none()
    }
}

impl fmt::Display for ShelfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            None => f.write_str("another transaction has come into the way"),
            Some(error) => error.fmt(f),
        }
    }
}

impl Error for ShelfError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.as_ref()?.source()
    }
}

/// Keeps journals in a [`Shelf`], such as a file with SQLite or a database that is not
/// PostgreSQL. It follows the same rules as [`PgStore`](https://docs.rs/ranvier/latest/ranvier/struct.PgStore.html),
/// but steps cannot take part in its transactions.
///
/// Several processes can have the same one. They hear of each other within seconds and not at
/// once. Their clocks should agree to a second: what waits for a time goes on by the clock of
/// whoever looks first. Who is dead does not depend on them.
#[derive(Clone)]
pub struct ShelfStore<S> {
    shelf: S,
    shared: Arc<Shared>,
    rules: Rules,
    /// Nothing: whoever is in the way is in this process, and goes away.
    limit: Option<Duration>,
}

struct Shared {
    changes: broadcast::Sender<Changed>,
    /// Executions that somebody in this process is about to go on with. Another process may be
    /// about to do the same: the first one that writes has it.
    held: Mutex<HashSet<String>>,
    clock: Mutex<Clock>,
    /// The last sign of life of each runner by its own clock, and when somebody here has seen it
    /// for the first time.
    signs: Mutex<HashMap<String, (Time, Instant)>>,
    /// The format was looked at.
    is_known: AtomicBool,
}

/// That of the machine, or of the runtime, which a test can stop.
#[derive(Clone, Copy)]
struct Clock {
    began: Option<(i64, Instant)>,
    /// How far a test has moved it.
    skipped: i64,
}

impl Clock {
    /// Nobody dies because a test skips some time.
    fn unmoved(&self) -> Time {
        match self.began {
            Some((time, since)) => Time(time).after(since.elapsed()),
            None => system(),
        }
    }

    fn now(&self) -> Time {
        Time(self.unmoved().0 + self.skipped)
    }
}

fn system() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Time(since.unwrap_or_default().as_millis() as i64)
}

/// `execution/{id}`. Its records are `record/{id}/{number}`.
#[derive(Serialize, Deserialize)]
struct Execution {
    revision: u64,
    workflow: String,
    head: Head,
    /// How many records it has.
    records: u64,
    /// Which of them is the end.
    end: Option<u64>,
    key: String,
    tenant: Option<String>,
    parent: Option<String>,
    started: Time,
    updated: Time,
    ended: Option<Time>,
    late: bool,
    /// How often there was trouble, and up to which one somebody was told.
    trouble: u64,
    troubled: Option<Time>,
    told: u64,
}

/// The write, the time, and a record. Another version may have written one that nobody here knows.
type Written = (Uuid, Time, Box<RawValue>);

/// `owned/{runner}/{id}`: the revision, and when there is something to do.
type Owned = (u64, Option<Time>);

/// `plan/{fingerprint}`.
#[derive(Serialize, Deserialize)]
struct Offered {
    plan: Plan,
    /// When it was offered for the first time.
    first: Time,
    /// Which offer it was.
    at: u64,
}

/// `runner/{id}`.
#[derive(Serialize, Deserialize)]
struct Seen {
    name: String,
    at: Time,
    plans: Vec<String>,
    schedules: Vec<String>,
}

/// Why something was not done.
enum Failed {
    Conflict,
    Store(StoreError),
}

type Tried<T> = std::result::Result<T, Failed>;

impl From<StoreError> for Failed {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<ShelfError> for Failed {
    fn from(error: ShelfError) -> Self {
        let Some(error) = error.0 else {
            return Self::Conflict;
        };
        tracing::warn!(%error, "the store cannot be reached");
        Self::Store(StoreError::Unavailable)
    }
}

impl From<serde_json::Error> for Failed {
    fn from(error: serde_json::Error) -> Self {
        Self::Store(StoreError::Corrupt(error.to_string()))
    }
}

/// Does something in a transaction, again if another one came into its way.
macro_rules! within {
    ($store:expr, $for_writing:expr, |$texts:ident| $work:expr) => {{
        let mut tries = 0;
        let ends = $store.limit.map(|limit| Instant::now() + limit);
        loop {
            let tried = async {
                let mut $texts = $store.begin($for_writing).await?;
                let answer = $work.await?;
                if $for_writing {
                    $texts.texts.commit().await?;
                }
                Ok((answer, $texts.changed))
            };
            let tried = until(ends, tried).await;
            if let Some(answer) = $store.after(tried, &mut tries, ends).await.transpose() {
                break answer;
            }
        }
    }};
}

async fn until<T>(ends: Option<Instant>, work: impl Future<Output = Tried<T>>) -> Tried<T> {
    let Some(ends) = ends else {
        return work.await;
    };
    timeout_at(ends, work).await.unwrap_or_else(|_| {
        tracing::warn!("the store does not answer in time");
        Err(StoreError::Unavailable.into())
    })
}

/// An execution that nobody else in this process goes on with meanwhile.
pub struct Hold {
    shared: Arc<Shared>,
    id: String,
}

impl Drop for Hold {
    fn drop(&mut self) {
        lock(&self.shared.held).remove(&self.id);
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<S> fmt::Debug for ShelfStore<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShelfStore")
    }
}

impl<S: Shelf> ShelfStore<S> {
    /// The journals that are in it, or none if it is empty.
    pub fn on(shelf: S) -> Self {
        Self::with_clock(shelf, None)
    }

    pub(crate) fn with_clock(shelf: S, began: Option<Instant>) -> Self {
        let clock = Clock {
            began: began.map(|began| (system().0, began)),
            skipped: 0,
        };
        let shared = Shared {
            changes: broadcast::channel(1024).0,
            held: Mutex::default(),
            clock: Mutex::new(clock),
            signs: Mutex::default(),
            is_known: AtomicBool::new(false),
        };
        Self {
            shelf,
            shared: Arc::new(shared),
            rules: Rules::default(),
            limit: Some(LIMIT),
        }
    }

    /// It waits for nobody but this process.
    pub(crate) fn without_limit(mut self) -> Self {
        self.limit = None;
        self
    }

    /// The time limit of one operation, 10 seconds if not set.
    #[must_use]
    pub fn timeout(mut self, limit: Duration) -> Self {
        self.limit = Some(limit);
        self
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
        let mut clock = lock(&self.shared.clock);
        clock.skipped = time - clock.unmoved().0;
        drop(clock);
        self
    }

    /// The clock goes on by this much at once. What waits for a time that is over
    /// then goes on; what begins to wait later waits from then on. See
    /// [`to_the_end`](crate::testing::to_the_end), which does this by itself.
    #[cfg(any(test, feature = "testing"))]
    pub fn skip(&self, time: Duration) {
        let now = lock(&self.shared.clock).now();
        self.skip_to(now.after(time).0);
    }

    /// The same shelf in a process whose clock is so many milliseconds ahead.
    #[cfg(test)]
    pub(crate) fn ahead(self, by: i64) -> Self {
        let mut clock = lock(&self.shared.clock);
        clock.began = Some((system().0 + by, Instant::now()));
        drop(clock);
        self
    }

    /// How many executions there are.
    #[cfg(test)]
    pub(crate) async fn count(&self) -> usize {
        let all = within!(self, false, |texts| texts.all("execution"));
        all.unwrap().len()
    }

    fn hold(&self, id: &str) -> Option<Hold> {
        let is_free = lock(&self.shared.held).insert(id.to_owned());
        is_free.then(|| Hold {
            shared: self.shared.clone(),
            id: id.to_owned(),
        })
    }

    async fn begin(&self, for_writing: bool) -> Tried<Texts<S::Transaction>> {
        let clock = *lock(&self.shared.clock);
        let mut texts = Texts {
            texts: self.shelf.begin(for_writing).await?,
            now: clock.now(),
            unmoved: clock.unmoved(),
            changed: Vec::new(),
            shared: self.shared.clone(),
        };
        if !self.shared.is_known.load(Ordering::Relaxed) {
            match texts.texts.get("format").await?.as_deref() {
                None if for_writing => texts.texts.put("format", Some(FORMAT)).await?,
                None => {}
                Some(FORMAT) => self.shared.is_known.store(true, Ordering::Relaxed),
                Some(other) => {
                    let found = other.parse().unwrap_or(-1);
                    return Err(StoreError::Format { found }.into());
                }
            }
        }
        Ok(texts)
    }

    /// What is to be done after the transaction, or nothing if it is to be tried again.
    async fn after<T>(
        &self,
        tried: Tried<(T, Vec<Changed>)>,
        tries: &mut u64,
        ends: Option<Instant>,
    ) -> Result<Option<T>> {
        *tries += 1;
        match tried {
            Ok((answer, changed)) => {
                for changed in changed {
                    _ = self.shared.changes.send(changed);
                }
                Ok(Some(answer))
            }
            Err(Failed::Store(error)) => Err(error),
            Err(Failed::Conflict) if ends.is_some_and(|ends| ends <= Instant::now()) => {
                tracing::warn!(tries, "somebody was in the way each time");
                Err(StoreError::Unavailable)
            }
            // Most of them go away by themselves.
            Err(Failed::Conflict) if *tries < 5 => {
                tokio::task::yield_now().await;
                Ok(None)
            }
            Err(Failed::Conflict) => {
                let some = Uuid::new_v4().as_u128() as u64 % (*tries * 2).min(200);
                tokio::time::sleep(Duration::from_millis(some)).await;
                Ok(None)
            }
        }
    }
}

/// A transaction, and what it is to tell of afterwards.
struct Texts<T> {
    texts: T,
    now: Time,
    unmoved: Time,
    changed: Vec<Changed>,
    shared: Arc<Shared>,
}

/// What may be deleted.
#[derive(Clone, Copy)]
struct Old<'a> {
    workflow: &'a str,
    older_than: Duration,
    tenant: Option<&'a str>,
}

impl Old<'_> {
    fn is(&self, its: &Execution, now: Time) -> bool {
        let tenant = self.tenant;
        its.workflow == self.workflow
            && (tenant.is_none() || its.tenant.as_deref() == tenant)
            && its.ended.is_some_and(|it| it.after(self.older_than) < now)
    }
}

/// Goes through what has something to do and belongs to nobody who lives.
#[derive(Default)]
struct Free {
    /// Those of the dead, and the next ones that nobody has, each with its time.
    dead: VecDeque<(Option<Time>, String)>,
    due: VecDeque<(Option<Time>, String)>,
    /// The last one of these that was found, if there may be more.
    after: Option<String>,
}

impl Free {
    fn pop(&mut self) -> Option<String> {
        let is_due = match (self.dead.front(), self.due.front()) {
            (Some(dead), Some(due)) => due.0 < dead.0,
            (dead, _) => dead.is_none(),
        };
        let first = match is_due {
            true => self.due.pop_front(),
            false => self.dead.pop_front(),
        };
        first.map(|(_, id)| id)
    }
}

impl<T: ShelfTransaction> Texts<T> {
    async fn get<V: DeserializeOwned>(&mut self, kind: &str, name: &str) -> Tried<Option<V>> {
        let text = self.texts.get(&format!("{kind}/{name}")).await?;
        Ok(text.map(|text| serde_json::from_str(&text)).transpose()?)
    }

    async fn put<V: Serialize>(&mut self, kind: &str, name: &str, value: &V) -> Tried<()> {
        let text = serde_json::to_string(value)?;
        Ok(self
            .texts
            .put(&format!("{kind}/{name}"), Some(&text))
            .await?)
    }

    /// Some below `kind` after this one, without the beginning of their names.
    async fn page(&mut self, kind: &str, after: &str, most: usize) -> Tried<Vec<(String, String)>> {
        // `0` comes after `/`.
        let (after, before) = (format!("{kind}/{after}"), format!("{kind}0"));
        let mut found = self.texts.range(&after, &before, most).await?;
        for (name, _) in &mut found {
            name.drain(..=kind.len());
        }
        Ok(found)
    }

    async fn all(&mut self, kind: &str) -> Tried<Vec<(String, String)>> {
        let mut all: Vec<(String, String)> = Vec::new();
        loop {
            let after = all.last().map_or("", |(name, _)| name).to_owned();
            let page = self.page(kind, &after, PAGE).await?;
            let is_last = page.len() < PAGE;
            all.extend(page);
            if is_last {
                return Ok(all);
            }
        }
    }

    async fn execution(&mut self, id: &str) -> Tried<Option<Execution>> {
        self.get("execution", id).await
    }

    async fn revision(&mut self, id: &str) -> Tried<u64> {
        Ok(self.execution(id).await?.map_or(0, |it| it.revision))
    }

    async fn records(&mut self, id: &str) -> Tried<Vec<Written>> {
        let all = self.all(&format!("record/{id}")).await?;
        let read = all.iter().map(|(_, text)| serde_json::from_str(text));
        Ok(read.collect::<Result<_, _>>()?)
    }

    async fn record(&mut self, id: &str, number: u64) -> Tried<Option<Record>> {
        let written = self.get(&format!("record/{id}"), &numbered(number)).await?;
        Ok(written.map(|(_, _, text): Written| record(&text)))
    }

    async fn loaded(&mut self, id: String, its: Execution) -> Tried<Loaded> {
        let records = self.records(&id).await?;
        let records = records.iter().map(|(_, _, text)| record(text)).collect();
        Ok(its.loaded(id, records))
    }

    async fn setting(&mut self) -> Tried<Setting> {
        Ok(self.get("setting", "all").await?.unwrap_or_default())
    }

    /// Whether a runner has given a sign of life for so long. Its clock may be another one, so
    /// what counts is that the sign has changed, by the clock here. Somebody who is dead already
    /// is so only after a while for whoever has not seen them before.
    fn lives(&self, runner: &str, seen: &Seen, dead_after: Duration) -> bool {
        let mut signs = lock(&self.shared.signs);
        match signs.get(runner) {
            Some((at, since)) if *at == seen.at => since.elapsed() < dead_after,
            _ => {
                signs.insert(runner.to_owned(), (seen.at, Instant::now()));
                !dead_after.is_zero()
            }
        }
    }

    /// The runners that live.
    async fn living(&mut self, dead_after: Duration) -> Tried<HashMap<String, Seen>> {
        let mut living = HashMap::new();
        for (id, text) in self.all("runner").await? {
            living.insert(id, serde_json::from_str(&text)?);
        }
        lock(&self.shared.signs).retain(|id, _| living.contains_key(id));
        living.retain(|id, seen| self.lives(id, seen, dead_after));
        Ok(living)
    }

    /// A sign of life.
    async fn sign(&mut self, runner: &str, seen: &Seen) -> Tried<()> {
        let sign = (seen.at, Instant::now());
        lock(&self.shared.signs).insert(runner.to_owned(), sign);
        self.put("runner", runner, seen).await
    }

    /// Makes a definition known, or the latest one of its workflow.
    async fn offer(&mut self, plan: &Arc<Plan>, is_latest: bool) -> Tried<()> {
        let name = plan.fingerprint();
        let known: Option<Offered> = self.get("plan", &name).await?;
        if known.is_some() && !is_latest {
            return Ok(());
        }
        let at = self.get("offers", "all").await?.unwrap_or(0) + 1;
        self.put("offers", "all", &at).await?;
        let offered = Offered {
            plan: Plan::clone(plan),
            first: known.map_or(self.now, |known| known.first),
            at,
        };
        self.put("plan", &name, &offered).await
    }

    /// Whether a schedule is as it was, and nobody holds it.
    async fn fits(&mut self, advance: &Advance) -> Tried<bool> {
        let entry: Option<Entry> = self.get("schedule", &advance.name).await?;
        Ok(match (entry, &advance.before) {
            (None, None) => true,
            (Some(entry), Some((fingerprint, next))) => {
                !entry.held && entry.fingerprint == *fingerprint && entry.next == *next
            }
            _ => false,
        })
    }

    async fn advance(&mut self, advance: &Advance) -> Tried<()> {
        let before: Option<Entry> = self.get("schedule", &advance.name).await?;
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
        self.put("schedule", &advance.name, &entry).await
    }

    /// Keeps an execution after a change, with what it is found by.
    async fn keep(
        &mut self,
        id: &str,
        before: &[(String, String)],
        its: &Execution,
        call: Call,
    ) -> Tried<()> {
        let marks = its.marks(id);
        for (name, _) in before {
            if marks.iter().all(|(own, _)| own != name) {
                self.texts.put(name, None).await?;
            }
        }
        for mark in marks.iter().filter(|mark| !before.contains(mark)) {
            self.texts.put(&mark.0, Some(&mark.1)).await?;
        }
        self.changed.push(Changed::One {
            id: id.into(),
            revision: its.revision,
            calls: call,
        });
        self.put("execution", id, its).await
    }

    async fn add(
        &mut self,
        id: &str,
        its: &mut Execution,
        write: Uuid,
        records: &[Record],
    ) -> Tried<()> {
        its.revision += 1;
        its.updated = self.now;
        for record in records {
            its.records += 1;
            match record {
                Record::Late { .. } => its.late = true,
                Record::Ended(_) => _ = its.end.get_or_insert(its.records),
                _ => {}
            }
            let written: Written = (write, self.now, to_raw_value(record)?);
            let number = numbered(its.records);
            self.put(&format!("record/{id}"), &number, &written).await?;
        }
        Ok(())
    }

    /// Writes a change that fits.
    async fn write(&mut self, change: &Change, call: Call) -> Tried<()> {
        if let Some(Birth { plan, .. }) = &change.birth {
            self.offer(plan, false).await?;
        }
        let its = self.execution(&change.id).await?;
        let before = its.as_ref().map_or(Vec::new(), |its| its.marks(&change.id));
        let mut its = match its {
            Some(its) => its,
            None => Execution::new(change, self.now)?,
        };
        its.head = change.head.clone();
        let has_ended = its.head.phase.has_ended();
        its.ended = has_ended.then(|| its.ended.unwrap_or(self.now));
        if change.troubles {
            its.trouble += 1;
            its.troubled = Some(self.now);
        }
        self.add(&change.id, &mut its, change.write, &change.records)
            .await?;
        self.keep(&change.id, &before, &its, call).await
    }

    /// Something new for an execution that has not ended.
    async fn touch(&mut self, id: &str, write: Uuid, records: &[Record]) -> Tried<()> {
        let its = self.execution(id).await?.filter(|its| its.ended.is_none());
        let Some(mut its) = its else { return Ok(()) };
        let before = its.marks(id);
        its.head.wake_at = Some(Time::AT_ONCE);
        its.head.stands = false;
        self.add(id, &mut its, write, records).await?;
        self.keep(id, &before, &its, Call::Runners).await
    }

    /// Why a change does nothing, if that is so.
    async fn misfit(&mut self, change: &Change) -> Tried<Option<Appended<Infallible>>> {
        let revision = self.revision(&change.id).await?;
        if revision != change.expect || (revision == 0 && change.birth.is_none()) {
            return Ok(Some(Appended::Changed(None)));
        }
        if let (Some(birth), Some(Record::Started(started))) =
            (&change.birth, change.records.first())
        {
            let setting = self.setting().await?;
            if !birth.belongs && setting.mode != Mode::Open {
                return Ok(Some(Appended::NotAccepting));
            }
            let is_open = started.sealed_by.is_none() && started.parent.is_none();
            if setting.requires_encryption && is_open {
                return Ok(Some(Appended::NotSealed));
            }
        }
        for beside in &change.beside {
            let fits = match beside {
                Beside::Start(child) if self.revision(&child.id).await? != 0 => {
                    let why = "a child is there already".to_owned();
                    return Err(StoreError::Corrupt(why).into());
                }
                Beside::Note(note) => self.revision(&note.id).await? == note.expect,
                Beside::Told { id, number } => {
                    let its = self.execution(id).await?;
                    its.is_some_and(|its| its.told < *number)
                }
                Beside::Advance(advance) => self.fits(advance).await?,
                Beside::Start(_) | Beside::Cancel { .. } => true,
            };
            if !fits {
                return Ok(Some(Appended::Changed(None)));
            }
        }
        Ok(None)
    }

    async fn append(&mut self, change: &Change) -> Tried<Appended<Infallible>> {
        if let Some(misfit) = self.misfit(change).await? {
            return Ok(misfit);
        }
        for beside in &change.beside {
            match beside {
                Beside::Start(other) | Beside::Note(other) => {
                    self.write(other, Call::Runners).await?;
                }
                Beside::Cancel { id, by } => {
                    let record = Record::Requested {
                        what: Request::Cancel,
                        by: by.clone(),
                    };
                    self.touch(id, change.write, &[record]).await?;
                }
                Beside::Told { id, number } => {
                    if let Some(mut its) = self.execution(id).await? {
                        its.told = *number;
                        if its.told >= its.trouble {
                            self.texts.put(&format!("trouble/{id}"), None).await?;
                        }
                        self.put("execution", id, &its).await?;
                    }
                }
                Beside::Advance(advance) => self.advance(advance).await?,
            }
        }
        self.write(change, change.calls).await?;
        if let Some(parent) = &change.wakes {
            self.touch(parent, change.write, &[]).await?;
        }
        Ok(Appended::Written)
    }

    async fn ends(&mut self, ids: &[String]) -> Tried<Vec<Ended>> {
        let mut ends = Vec::new();
        for id in ids {
            let its = self.execution(id).await?;
            if let Some((number, key)) = its.and_then(|its| Some((its.end?, its.key)))
                && let Some(record) = self.record(id, number).await?
            {
                ends.push(Ended {
                    id: id.clone(),
                    key,
                    number,
                    record,
                });
            }
        }
        Ok(ends)
    }

    async fn register(&mut self, runner: Uuid, seen: Seen, plans: &[Arc<Plan>]) -> Tried<()> {
        for plan in plans {
            self.offer(plan, false).await?;
        }
        // Some of those that are gone. Its id is random, and so are they.
        for (id, text) in self.page("runner", &runner.to_string(), 100).await? {
            let other: Seen = serde_json::from_str(&text)?;
            if other.at.after(FORGOTTEN) < self.unmoved {
                self.texts.put(&format!("runner/{id}"), None).await?;
            }
        }
        self.sign(&runner.to_string(), &seen).await
    }

    async fn beat(&mut self, runner: Uuid) -> Tried<Option<Beat>> {
        let name = runner.to_string();
        let Some(mut seen) = self.get::<Seen>("runner", &name).await? else {
            return Ok(None);
        };
        seen.at = self.unmoved;
        self.sign(&name, &seen).await?;
        let owned = self.all(&format!("owned/{name}")).await?;
        let owned = owned
            .into_iter()
            .map(|(id, text)| Ok((id, serde_json::from_str::<Owned>(&text)?.0)));
        Ok(Some(Beat {
            now: self.now,
            owned: owned.collect::<Tried<_>>()?,
            mode: self.setting().await?.mode,
        }))
    }

    /// None at all for a runner that is not known, or if the store is stopped; else with the
    /// definitions that it has.
    async fn free(&mut self, runner: Uuid, dead_after: Duration) -> Tried<(Free, Vec<String>)> {
        let mut free = Free::default();
        let seen: Option<Seen> = self.get("runner", &runner.to_string()).await?;
        let Some(seen) = seen else {
            return Ok((free, Vec::new()));
        };
        if self.setting().await?.mode == Mode::Stopped {
            return Ok((free, Vec::new()));
        }
        let (mut dead, mut after) = (Vec::new(), String::new());
        while let Some((name, _)) = self.page("owned", &after, 1).await?.pop() {
            let owner = name.split('/').next().unwrap_or_default();
            let its: Option<Seen> = self.get("runner", owner).await?;
            if !its.is_some_and(|its| self.lives(owner, &its, dead_after)) {
                for (id, text) in self.all(&format!("owned/{owner}")).await? {
                    let (_, time): Owned = serde_json::from_str(&text)?;
                    dead.push((time, id));
                }
            }
            after = format!("{owner}0");
        }
        dead.sort();
        free.dead = dead.into();
        free.after = Some("due/".to_owned());
        Ok((free, seen.plans))
    }

    /// The one that has waited longest.
    async fn next(
        &mut self,
        free: &mut Free,
        except: &[String],
    ) -> Tried<Option<(String, Execution)>> {
        loop {
            if free.due.is_empty()
                && let Some(after) = free.after.take()
            {
                let before = format!("due/{}/", timed(Time(self.now.0 + 1)));
                let due = self.texts.range(&after, &before, 100).await?;
                if due.len() == 100 {
                    free.after = due.last().map(|(name, _)| name.clone());
                }
                let due = due.iter().filter_map(|(name, _)| {
                    let (time, id) = name.strip_prefix("due/")?.split_once('/')?;
                    Some((Some(Time(time.parse().ok()?)), id.to_owned()))
                });
                free.due.extend(due);
            }
            let Some(id) = free.pop() else {
                return Ok(None);
            };
            if !except.contains(&id)
                && let Some(its) = self.execution(&id).await?
                && its.ended.is_none()
            {
                return Ok(Some((id, its)));
            }
        }
    }

    async fn claim(
        &mut self,
        store: &ShelfStore<impl Shelf>,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Tried<Option<(Loaded, Hold)>> {
        let (mut free, plans) = self.free(runner, dead_after).await?;
        while let Some((id, its)) = self.next(&mut free, except).await? {
            if plans.contains(&its.head.plan)
                && let Some(hold) = store.hold(&id)
            {
                return Ok(Some((self.loaded(id, its).await?, hold)));
            }
        }
        Ok(None)
    }

    async fn claim_stranger(
        &mut self,
        store: &ShelfStore<impl Shelf>,
        (runner, dead_after, ignored_for): (Uuid, Duration, Duration),
        except: &[String],
    ) -> Tried<Option<Stranger<Hold>>> {
        let (mut free, plans) = self.free(runner, dead_after).await?;
        let mut theirs: Option<HashSet<String>> = None;
        // The latest definition of each workflow that this one has.
        let mut own: HashMap<String, u64> = HashMap::new();
        for plan in &plans {
            if let Some(offered) = self.get::<Offered>("plan", plan).await? {
                let at = own.entry(offered.plan.name.clone()).or_default();
                *at = offered.at.max(*at);
            }
        }
        while let Some((id, its)) = self.next(&mut free, except).await? {
            let theirs = match &mut theirs {
                Some(theirs) => theirs,
                None => {
                    let living = self.living(dead_after).await?.into_values();
                    theirs.insert(living.flat_map(|seen| seen.plans).collect())
                }
            };
            if theirs.contains(&its.head.plan) {
                continue;
            }
            let Some(at) = own.get(&its.workflow) else {
                continue;
            };
            let Some(offered) = self.get::<Offered>("plan", &its.head.plan).await? else {
                continue;
            };
            let is_later = *at > offered.at;
            let due = its.head.wake_at.map(|time| time.after(ignored_for));
            let is_ignored =
                due.is_none_or(|due| due <= self.now) && its.updated.after(ignored_for) <= self.now;
            if (is_later || is_ignored)
                && let Some(hold) = store.hold(&id)
            {
                return Ok(Some(Stranger {
                    loaded: self.loaded(id, its).await?,
                    hold,
                    is_later,
                }));
            }
        }
        Ok(None)
    }

    async fn is_later(&mut self, fingerprint: &str, than: &str) -> Tried<bool> {
        let own: Option<Offered> = self.get("plan", fingerprint).await?;
        let other: Option<Offered> = self.get("plan", than).await?;
        Ok(own.is_none_or(|own| other.is_none_or(|other| own.at > other.at)))
    }

    /// Some of them, and where to go on.
    async fn list(
        &mut self,
        filter: &Filter,
        tenant: Option<&str>,
        after: &str,
        most: usize,
    ) -> Tried<(Vec<Summary>, Option<String>)> {
        let has_ended = filter.state.is_none_or(Phase::has_ended);
        let kind = match &filter.parent {
            Some(parent) => format!("child/{parent}"),
            None if filter.unfinished || !has_ended => "open".to_owned(),
            None => "execution".to_owned(),
        };
        let mut found = Vec::new();
        let page = self.page(&kind, after, PAGE).await?;
        let last = page.last().filter(|_| page.len() == PAGE);
        let last = last.map(|(id, _)| id.clone());
        for (id, text) in page {
            let its = match kind == "execution" {
                true => Some(serde_json::from_str(&text)?),
                false => self.execution(&id).await?,
            };
            if let Some(its) = its.filter(|its| its.is_meant(filter, tenant, self.now)) {
                let first = self.record(&id, 1).await?;
                found.push(Summary::of(&its.loaded(id, Vec::from_iter(first))));
            }
            if found.len() == most {
                return Ok((found, None));
            }
        }
        Ok((found, last))
    }

    async fn troubled(&mut self, workflow: &str, after: &str) -> Tried<Vec<Troubled>> {
        let mut first: Option<Time> = None;
        for (_, text) in self.all("plan").await? {
            let offered: Offered = serde_json::from_str(&text)?;
            if offered.plan.name == workflow {
                first = Some(first.map_or(offered.first, |first| first.min(offered.first)));
            }
        }
        let (mut found, mut after) = (Vec::new(), after.to_owned());
        while first.is_some() && found.is_empty() {
            let page = self.page("trouble", &after, PAGE).await?;
            let Some((last, _)) = page.last() else { break };
            after.clone_from(last);
            for (id, _) in page {
                let its = self.execution(&id).await?;
                if let Some(its) = its.filter(|its| its.troubled >= first) {
                    let number = its.trouble;
                    found.push(Troubled { id, number });
                }
            }
        }
        Ok(found)
    }

    /// Whether it is there, may be deleted, and belongs to no other one.
    async fn is_old(&mut self, id: &str, old: Old<'_>) -> Tried<bool> {
        let its = self.execution(id).await?;
        Ok(match its.filter(|its| old.is(its, self.now)) {
            Some(its) => match &its.parent {
                Some(parent) => self.execution(parent).await?.is_none(),
                None => true,
            },
            None => false,
        })
    }

    /// The next one that may be deleted, or how far there is none.
    async fn next_old(&mut self, old: Old<'_>, after: &str) -> Tried<Option<(String, bool)>> {
        let page = self.page("execution", after, PAGE).await?;
        let last = page.last().map(|(id, _)| (id.clone(), false));
        for (id, text) in page {
            if old.is(&serde_json::from_str(&text)?, self.now) && self.is_old(&id, old).await? {
                return Ok(Some((id, true)));
            }
        }
        Ok(last)
    }

    /// Deletes one with all that belongs to it, if all of them have ended.
    async fn delete(&mut self, root: &str, old: Old<'_>) -> Tried<u64> {
        // Somebody else may have done it since it was found.
        if !self.is_old(root, old).await? {
            return Ok(0);
        }
        let mut tree = vec![root.to_owned()];
        let mut marks = Vec::new();
        let mut seen = 0;
        while let Some(id) = tree.get(seen).cloned() {
            seen += 1;
            let Some(its) = self.execution(&id).await? else {
                continue;
            };
            if its.late || its.ended.is_none() {
                return Ok(0);
            }
            marks.extend(its.marks(&id).into_iter().map(|(name, _)| name));
            let children = self.all(&format!("child/{id}")).await?;
            tree.extend(children.into_iter().map(|(id, _)| id));
        }
        for id in &tree {
            let kind = format!("record/{id}");
            for (number, _) in self.all(&kind).await? {
                self.texts.put(&format!("{kind}/{number}"), None).await?;
            }
            marks.push(format!("execution/{id}"));
        }
        for name in marks {
            self.texts.put(&name, None).await?;
        }
        Ok(tree.len() as u64)
    }

    async fn schedules(&mut self, dead_after: Duration) -> Tried<Vec<Entry>> {
        let living = self.living(dead_after).await?;
        let rules: HashSet<_> = living.into_values().flat_map(|it| it.schedules).collect();
        let mut entries = Vec::new();
        for (_, text) in self.all("schedule").await? {
            let mut entry: Entry = serde_json::from_str(&text)?;
            entry.has_runner = rules.contains(&entry.fingerprint);
            if let Some(last) = &entry.last {
                let last = self.execution(last).await?;
                entry.is_running = last.is_some_and(|last| last.ended.is_none());
            }
            entries.push(entry);
        }
        Ok(entries)
    }

    async fn set_schedule(&mut self, advance: &Advance) -> Tried<bool> {
        let fits = self.fits(advance).await?;
        if fits {
            self.advance(advance).await?;
        }
        Ok(fits)
    }

    async fn hold_schedule(&mut self, name: &str, by: &Actor, reason: Option<&str>) -> Tried<bool> {
        let Some(mut entry) = self.get::<Entry>("schedule", name).await? else {
            return Ok(false);
        };
        if entry.held && reason.is_none() {
            entry.next = None;
        }
        entry.held = reason.is_some();
        entry.by = Some(by.clone());
        entry.reason = reason.map(ToOwned::to_owned);
        self.changed.push(Changed::Anything);
        self.put("schedule", name, &entry).await?;
        Ok(true)
    }

    async fn delete_schedule(&mut self, name: &str, dead_after: Duration) -> Tried<bool> {
        let entries = self.schedules(dead_after).await?;
        let is_gone = entries.iter().any(|it| it.name == name && !it.has_runner);
        if is_gone {
            self.texts.put(&format!("schedule/{name}"), None).await?;
        }
        Ok(is_gone)
    }

    async fn change_setting(&mut self, change: impl FnOnce(&mut Setting, Time)) -> Tried<bool> {
        let mut setting = self.setting().await?;
        change(&mut setting, self.now);
        self.changed.push(Changed::Anything);
        self.put("setting", "all", &setting).await?;
        Ok(true)
    }
}

/// So that they are in the order of their bytes.
fn numbered(number: u64) -> String {
    format!("{number:010}")
}

fn timed(time: Time) -> String {
    format!("{:015}", time.0.max(0))
}

fn record(text: &RawValue) -> Record {
    serde_json::from_str(text.get()).unwrap_or_else(|error| Record::Unread(error.to_string()))
}

impl Execution {
    fn new(change: &Change, now: Time) -> Tried<Self> {
        let (Some(birth), Some(Record::Started(started))) = (&change.birth, change.records.first())
        else {
            return Err(StoreError::Corrupt("it does not begin with its start".into()).into());
        };
        let Started {
            key,
            caller,
            parent,
            ..
        } = started;
        Ok(Self {
            revision: 0,
            workflow: birth.plan.name.clone(),
            head: change.head.clone(),
            records: 0,
            end: None,
            key: key.clone(),
            tenant: caller.tenant.clone(),
            parent: parent.clone(),
            started: now,
            updated: now,
            ended: None,
            late: false,
            trouble: 0,
            troubled: None,
            told: 0,
        })
    }

    /// The other names by which it is found, each with a text.
    fn marks(&self, id: &str) -> Vec<(String, String)> {
        let mut marks = Vec::new();
        let mut mark = |name: String, text: String| marks.push((name, text));
        let yes = || "true".to_owned();
        if let Some(parent) = &self.parent {
            mark(format!("child/{parent}/{id}"), yes());
        }
        if self.trouble > self.told {
            mark(format!("trouble/{id}"), yes());
        }
        if self.ended.is_none() {
            mark(format!("open/{id}"), yes());
        }
        match (&self.head.owner, self.head.wake_at) {
            (Some(owner), time) => {
                let owned: Owned = (self.revision, time);
                mark(
                    format!("owned/{owner}/{id}"),
                    serde_json::json!(owned).to_string(),
                );
            }
            (None, Some(time)) if self.ended.is_none() => {
                mark(format!("due/{}/{id}", timed(time)), yes());
            }
            _ => {}
        }
        marks
    }

    fn is_meant(&self, filter: &Filter, tenant: Option<&str>, now: Time) -> bool {
        let its = |own: Option<&str>, its: Option<&str>| own.is_none() || own == its;
        let quiet = filter.unchanged_for;
        its(filter.workflow.as_deref(), Some(&self.workflow))
            && its(filter.parent.as_deref(), self.parent.as_deref())
            && its(filter.tenant.as_deref(), self.tenant.as_deref())
            && its(tenant, self.tenant.as_deref())
            && filter.state.is_none_or(|state| state == self.head.phase)
            && (!filter.unfinished || self.ended.is_none())
            && quiet.is_none_or(|quiet| self.updated.after(quiet) <= now)
    }

    fn loaded(self, id: String, records: Vec<Record>) -> Loaded {
        Loaded {
            id,
            revision: self.revision,
            workflow: self.workflow,
            head: self.head,
            records,
            seal: None,
            times: (self.started, self.updated, self.ended),
        }
    }
}

impl<S: Shelf> Backend for ShelfStore<S> {
    type Hold = Hold;

    type Lent = Infallible;

    async fn append(&self, hold: Option<Hold>, change: &Change) -> Result<Appended<Hold>> {
        let appended = within!(self, true, |texts| texts.append(change));
        Ok(match appended? {
            Appended::Written => Appended::Written,
            Appended::NotAccepting => Appended::NotAccepting,
            Appended::NotSealed => Appended::NotSealed,
            _ => Appended::Changed(hold),
        })
    }

    async fn is_written(&self, id: &str, write: Uuid) -> Result<bool> {
        let records = within!(self, false, |texts| texts.records(id));
        Ok(records?.iter().any(|(by, ..)| *by == write))
    }

    async fn load(&self, _: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>> {
        within!(self, false, |texts| async {
            Tried::Ok(match texts.execution(id).await? {
                Some(its) => Some(texts.loaded(id.to_owned(), its).await?),
                None => None,
            })
        })
    }

    async fn ends(&self, _: Option<&mut Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        within!(self, false, |texts| texts.ends(ids))
    }

    async fn plan(&self, _: Option<&mut Hold>, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        let offered: Result<Option<Offered>> =
            within!(self, false, |texts| texts.get("plan", fingerprint));
        Ok(offered?.map(|offered| Arc::new(offered.plan)))
    }

    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        within!(self, true, |texts| {
            let seen = Seen {
                name: name.to_owned(),
                at: texts.unmoved,
                plans: plans.iter().map(|plan| plan.fingerprint()).collect(),
                schedules: schedules.to_vec(),
            };
            texts.register(runner, seen, plans)
        })
    }

    async fn runners(&self, dead_after: Duration) -> Result<Vec<Sign>> {
        let living = within!(self, false, |texts| texts.living(dead_after));
        let skipped = lock(&self.shared.clock).skipped;
        let sign = |seen: Seen| Sign {
            name: seen.name,
            seen_at: seen.at.0 + skipped,
            plans: seen.plans,
        };
        let mut living: Vec<_> = living?.into_values().map(sign).collect();
        living.sort_by(|one, other| one.name.cmp(&other.name));
        Ok(living)
    }

    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        within!(self, true, |texts| texts.beat(runner))
    }

    async fn leave(&self, runner: Uuid) -> Result<()> {
        let name = format!("runner/{runner}");
        within!(self, true, |texts| texts.texts.put(&name, None))
    }

    async fn claim(
        &self,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, Hold)>> {
        within!(self, false, |texts| texts
            .claim(self, runner, dead_after, except))
    }

    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead_after: Duration,
        ignored_for: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<Hold>>> {
        let who = (runner, dead_after, ignored_for);
        within!(self, false, |texts| texts.claim_stranger(self, who, except))
    }

    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        within!(self, true, |texts| texts.offer(plan, true))
    }

    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        within!(self, false, |texts| texts.is_later(fingerprint, than))
    }

    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        let (mut found, mut after) = (Vec::new(), Some(filter.after.clone()));
        // Each page is a transaction: with many of them it takes longer than one may.
        while let Some(last) = after {
            let most = filter.limit - found.len();
            let more = within!(self, false, |texts| texts.list(filter, tenant, &last, most));
            let (more, next) = more?;
            found.extend(more);
            after = next.filter(|_| found.len() < filter.limit);
        }
        Ok(found)
    }

    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        let records = within!(self, false, |texts| texts.records(id));
        Ok(records?.iter().map(|(_, at, _)| at.0).collect())
    }

    async fn mode(&self) -> Result<Setting> {
        within!(self, false, |texts| texts.setting())
    }

    async fn set_mode(&self, mode: Mode, by: &Actor, reason: &str) -> Result<bool> {
        within!(self, true, |texts| texts.change_setting(|setting, now| {
            setting.mode = mode;
            setting.by = Some(by.clone());
            setting.reason = Some(reason.to_owned());
            setting.at = Some(now.0);
        }))
    }

    fn changes(&self) -> Changes {
        self.shared.changes.subscribe()
    }

    async fn require_encryption(&self) -> Result<bool> {
        within!(self, true, |texts| texts
            .change_setting(|setting, _| setting.requires_encryption = true))
    }

    async fn troubled(&self, workflow: &str, after: &str) -> Result<Vec<Troubled>> {
        within!(self, false, |texts| texts.troubled(workflow, after))
    }

    async fn purge(
        &self,
        workflow: &str,
        older_than: Duration,
        tenant: Option<&str>,
        after: &str,
    ) -> Result<Option<(String, u64)>> {
        let old = Old {
            workflow,
            older_than,
            tenant,
        };
        let mut after = after.to_owned();
        // While it looks for one, it is in nobody's way.
        loop {
            match within!(self, false, |texts| texts.next_old(old, &after))? {
                None => return Ok(None),
                Some((last, false)) => after = last,
                Some((root, true)) => {
                    let deleted = within!(self, true, |texts| texts.delete(&root, old))?;
                    return Ok(Some((root, deleted)));
                }
            }
        }
    }

    async fn schedules(&self, dead_after: Duration) -> Result<Vec<Entry>> {
        within!(self, false, |texts| texts.schedules(dead_after))
    }

    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
        within!(self, true, |texts| texts.set_schedule(advance))
    }

    async fn hold_schedule(&self, name: &str, by: &Actor, reason: Option<&str>) -> Result<bool> {
        within!(self, true, |texts| texts.hold_schedule(name, by, reason))
    }

    async fn delete_schedule(&self, name: &str, dead_after: Duration) -> Result<bool> {
        within!(self, true, |texts| texts.delete_schedule(name, dead_after))
    }

    fn rules(&self) -> &Rules {
        &self.rules
    }

    #[cfg(any(test, feature = "testing"))]
    fn skip_to(&self, time: i64) {
        let mut clock = lock(&self.shared.clock);
        clock.skipped = clock.skipped.max(time - clock.unmoved().0);
        drop(clock);
        _ = self.shared.changes.send(Changed::Anything);
    }
}
