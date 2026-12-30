//! Tools for the tests of an application.
//!
//! **Time.** [`to_the_end`] waits for an execution, and does not wait for days:
//! if there is nothing to do but to wait for a time, the clock of a
//! [`MemoryStore`](crate::MemoryStore) goes there. A test can do that itself with
//! [`MemoryStore::skip`](crate::MemoryStore::skip), and choose the date with
//! [`MemoryStore::at`](crate::MemoryStore::at). A step that sleeps by itself
//! needs Tokio's own clock: `#[tokio::test(start_paused = true)]`.
//!
//! **Death.** [`Crashes`] lets the process of a runner die before and after
//! everything it writes, one place after the other, and another one goes on.
//!
//! **Another database.** [`check_shelf`] says whether your [`Shelf`](crate::Shelf) can keep
//! journals.

#[cfg(test)]
mod formats;
#[cfg(test)]
#[cfg_attr(not(feature = "encrypt"), allow(dead_code))]
mod rival;
mod shelf;
#[cfg(test)]
pub(crate) mod stores;
#[cfg(test)]
#[cfg(all(feature = "encrypt", feature = "schedule"))]
pub(crate) mod tests;

pub use shelf::check_shelf;

use crate::alive::Sign;
use crate::caller::{Actor, Caller};
use crate::client::{Client, End, Outcome};
use crate::flow::Workflow;
use crate::look::{Filter, Offer, Summary};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Time};
use crate::mode::{Mode, Setting};
use crate::operate::{ActError, Acted, Action, Decision};
use crate::runner::Runner;
use crate::schedule::{Advance, Entry};
use crate::step::Data;
use crate::store::backend::Backend;
use crate::store::{
    Appended, Beat, Change, Changes, Ended, Loaded, Result, Rules, Store, StoreError, Stranger,
    Troubled, Work,
};
use std::fmt;
use std::future::pending;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

/// One [`Crash`] after the other: first none at all, then one before and one
/// after each write of the runner, until there is no write left.
///
/// ```no_run
/// # async fn test<S: ranvier::Store>(open: fn() -> S, workflow: ranvier::Workflow<(), u32, u32>) {
/// use ranvier::testing::Crashes;
/// use ranvier::{Client, Flows, Runner};
///
/// for mut crash in Crashes::new() {
///     // Everything that does not die with the process: the store, the bank.
///     let client = Client::new(open());
///     let runner = |client: &_| Runner::new(client, (), Flows::new().with(workflow.clone()));
///     let outcome = crash
///         .run(&client, runner, async {
///             client.start(&workflow, "one", &1).await.unwrap();
///             client.wait(&workflow, "one").await.unwrap()
///         })
///         .await;
///     // Is the outcome right, and what the bank has?
/// }
/// # }
/// ```
///
/// A step whose effect must not be repeated waits for a person if the process
/// died during it. That is right, and a test has to expect it: `outcome` is
/// [`Held`](crate::Outcome::Held) then. If the test fails, the place of the
/// crash is printed.
#[derive(Debug, Default)]
pub struct Crashes {
    /// How many there were.
    count: usize,
    last: Option<Arc<Fate>>,
}

impl Crashes {
    /// From the beginning.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Iterator for Crashes {
    type Item = Crash;

    /// # Panics
    ///
    /// If the crash before was not used.
    fn next(&mut self) -> Option<Crash> {
        if let Some(last) = &self.last {
            assert!(
                last.has_run.load(Ordering::SeqCst),
                "the crash before was not used: call its `run`"
            );
            if self.count > 1 && !last.is_past() {
                return None;
            }
        }
        let fate = match self.count.checked_sub(1) {
            None => Fate::calm(),
            Some(number) if number % 2 == 0 => Fate::new(number / 2, Fault::DieBefore),
            Some(number) => Fate::new(number / 2, Fault::DieAfter),
        };
        self.count += 1;
        self.last = Some(fate.clone());
        Some(Crash { fate })
    }
}

/// A process that dies at one place, see [`Crashes`].
#[derive(Debug)]
pub struct Crash {
    fate: Arc<Fate>,
}

impl Crash {
    /// Runs `scenario` to its end, while a runner works on the store of
    /// `client`. When this one dies, `runner` makes another one that goes on at
    /// once: no test has to wait until the first one is taken for dead.
    ///
    /// Only what the runner writes counts, and not what `scenario` does with
    /// `client`. A runner dies with all its steps, but not with what they have
    /// spawned.
    ///
    /// # Panics
    ///
    /// If a runner ends by itself: it could not reach the store, or panicked.
    pub async fn run<S, A, T>(
        &mut self,
        client: &Client<S>,
        runner: impl Fn(&Client<Crashing<S>>) -> Runner<Crashing<S>, A>,
        scenario: impl Future<Output = T>,
    ) -> T
    where
        S: Store,
        A: Send + Sync + 'static,
    {
        self.fate.has_run.store(true, Ordering::SeqCst);
        let mut fate = self.fate.clone();
        let mut scenario = std::pin::pin!(scenario);
        loop {
            let store = Crashing {
                store: client.store.clone(),
                fate: fate.clone(),
            };
            let runner = runner(&Client::new(store));
            let (stop, stopped) = oneshot::channel::<()>();
            let mut running = tokio::spawn(runner.run(async { _ = stopped.await }));
            tokio::select! {
                value = &mut scenario => {
                    _ = stop.send(());
                    tokio::select! {
                        ended = &mut running => ended.expect("the runner panicked")
                            .expect("the runner reaches the store"),
                        () = fate.dies() => running.abort(),
                    }
                    return value;
                }
                ended = &mut running => panic!("the runner ended by itself: {ended:?}"),
                () = fate.dies() => running.abort(),
            }
            _ = running.await;
            // A connection that it had gives back its locks in a moment.
            tokio::time::sleep(Duration::from_millis(20)).await;
            let dead = *lock(&fate.runner);
            if let Some(dead) = dead {
                _ = client.store.leave(dead).await;
            }
            fate = Fate::calm();
        }
    }
}

impl fmt::Display for Crash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fate = &self.fate;
        let when = match fate.fault {
            _ if fate.at == usize::MAX => return f.write_str("no crash"),
            Fault::DieBefore => "before",
            _ => "after",
        };
        let what = lock(&fate.what);
        match &*what {
            Some(what) => write!(f, "a crash {when} it wrote: {what}"),
            None => write!(f, "a crash {when} write {} that never came", fate.at + 1),
        }
    }
}

impl Drop for Crash {
    #[allow(clippy::print_stderr, reason = "the test that fails shows it")]
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the test failed with {self}");
        }
    }
}

/// Waits until an execution has ended, and decides about every step that waits
/// for a person on the way, also in the executions that were started for its
/// steps. One person decides and another one agrees, so that nothing is in the
/// way. If all of it waits for a time, a retry too, the clock of a
/// [`MemoryStore`](crate::MemoryStore) goes there at once.
///
/// `decide` gets an [`Offer`] about each step. It says for whom to ask,
/// and with which key. Answer with what is really the case: whoever says that
/// something happened that did not has tested nothing.
///
/// # Errors
///
/// If the store does not answer, or does not take a decision.
///
/// # Panics
///
/// If the execution is paused, or waits for a person and there is no step to
/// decide about.
pub async fn to_the_end<S: Store, A, I: Data, O: Data>(
    client: &Client<S>,
    workflow: &Workflow<A, I, O>,
    id: &str,
    mut decide: impl FnMut(&Offer) -> Decision,
) -> Result<End<O>, ActError> {
    let mut pause = Duration::from_millis(20);
    let mut before = Vec::new();
    loop {
        let waits = client.wait(workflow, id);
        let is_held = match tokio::time::timeout(pause, waits).await {
            Ok(Ok(Outcome::Ended(end))) => return Ok(end),
            Ok(Ok(Outcome::Held(_))) => true,
            Ok(Ok(Outcome::Paused)) => panic!("{id} is paused"),
            Ok(Err(error)) => return Err(error.into()),
            // Perhaps it is an execution of a step that waits for a person.
            Err(_) => false,
        };
        let look = decide_all(client, id, &mut decide).await?;
        assert!(look.has_decided || !is_held, "nobody can decide about {id}");
        pause = match look.seen == before {
            // Another store may take days.
            true => pause.saturating_mul(2),
            false => Duration::from_millis(20),
        };
        // They are read one after the other. Only if nothing was written since
        // the last look, all of them did wait at the same moment.
        if let Some(time) = look.wakes_at.filter(|_| look.seen == before) {
            client.store.skip_to(time.0);
        }
        before = look.seen;
    }
}

/// What there is of an execution and of those that it waits for.
struct Look {
    has_decided: bool,
    /// Each with its revision.
    seen: Vec<(String, u64)>,
    /// When the next of them has something to do, if nobody works on one.
    wakes_at: Option<Time>,
}

async fn decide_all<S: Store>(
    client: &Client<S>,
    root: &str,
    decide: &mut impl FnMut(&Offer) -> Decision,
) -> Result<Look, ActError> {
    let tester = |who| {
        let caller = Caller::new(format!("ranvier:testing-{who}"));
        client.by(caller).across_tenants()
    };
    let (one, another) = (tester("one"), tester("another"));
    let (mut ids, mut has_decided) = (vec![root.to_owned()], false);
    let (mut wakes, mut all) = (Some(Vec::new()), Vec::new());
    while let Some(id) = ids.pop() {
        let seen = one.explain(&id).await?;
        let head = one.find(&id).await?.head;
        // Whoever works on one of them needs time that is not skipped. What is due
        // at once is due long ago: the clock does not go back to that.
        match head.owner {
            Some(_) => wakes = None,
            None => wakes.iter_mut().for_each(|it| it.extend(head.wake_at)),
        }
        all.push((id.clone(), seen.summary.revision));
        ids.extend(seen.awaited.into_iter().filter_map(|it| it.execution));
        // Every step that waits for a person can be done again.
        let first = |offer: &&Offer| offer.action == "run_again";
        for offer in seen.offers.iter().filter(first) {
            let action = Action::Settle {
                step: offer.step.clone().expect("it is about a step"),
                decision: decide(offer),
            };
            let revision = one.explain(&id).await?.summary.revision;
            let mut acted = one.act(&id, revision, action, "a test").await;
            if let Ok(Acted::Proposed { revision }) = acted {
                acted = another.act(&id, revision, Action::Approve, "").await;
            }
            match acted {
                // Or something else was written meanwhile, and it is asked again.
                Ok(_) | Err(ActError::Stale { .. }) => has_decided = true,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(Look {
        has_decided,
        seen: all,
        wakes_at: wakes.and_then(|wakes| wakes.into_iter().min()),
    })
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What goes wrong at a moment: a write to the journal, or an effect.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum Fault {
    DieBefore,
    DieAfter,
    /// The runner lives, but the store did not write and did not answer.
    NotWritten,
    /// The runner lives, and the store wrote and did not answer.
    NotConfirmed,
}

/// What is to happen to one runner.
#[derive(Debug)]
pub(crate) struct Fate {
    at: usize,
    fault: Fault,
    pub(crate) moments: AtomicUsize,
    dies: Notify,
    pub(crate) runner: Mutex<Option<Uuid>>,
    /// What was to be written at the moment.
    what: Mutex<Option<String>>,
    has_run: AtomicBool,
    /// Its signs of life do not reach the store.
    pub(crate) is_cut_off: AtomicBool,
    /// How old the time is that its signs of life are answered with, in milliseconds.
    pub(crate) lag: AtomicI64,
    /// The store does nothing and answers nothing.
    pub(crate) is_down: AtomicBool,
    /// How often a journal was read.
    pub(crate) loads: AtomicUsize,
    /// How many of the next writes are not written, without an answer.
    pub(crate) unwritten: AtomicUsize,
}

impl Fate {
    /// The one of a runner that nothing happens to.
    pub(crate) fn calm() -> Arc<Self> {
        Self::new(usize::MAX, Fault::DieBefore)
    }

    pub(crate) fn new(at: usize, fault: Fault) -> Arc<Self> {
        Arc::new(Self {
            at,
            fault,
            moments: AtomicUsize::new(0),
            dies: Notify::new(),
            runner: Mutex::default(),
            what: Mutex::default(),
            has_run: AtomicBool::new(false),
            is_cut_off: AtomicBool::new(false),
            lag: AtomicI64::new(0),
            is_down: AtomicBool::new(false),
            loads: AtomicUsize::new(0),
            unwritten: AtomicUsize::new(0),
        })
    }

    pub(crate) fn moment(&self) -> Option<Fault> {
        let moment = self.moments.fetch_add(1, Ordering::SeqCst);
        (moment == self.at).then_some(self.fault)
    }

    fn is_there(&self) -> Result<()> {
        match self.is_down.load(Ordering::SeqCst) {
            true => Err(StoreError::Unavailable),
            false => Ok(()),
        }
    }

    pub(crate) async fn dies(&self) {
        self.dies.notified().await;
    }

    /// Whether what was to happen has happened.
    pub(crate) fn is_past(&self) -> bool {
        self.moments.load(Ordering::SeqCst) > self.at
    }

    pub(crate) async fn die<T>(&self) -> T {
        self.dies.notify_one();
        pending().await
    }
}

/// What a change is about, for people.
fn told(change: &Change) -> String {
    let of = |record: &Record| {
        let row = record.row().ok()?;
        Some(match record.step() {
            Some(step) => format!("{} {step}", row.kind),
            None => row.kind,
        })
    };
    let records: Vec<_> = change.records.iter().filter_map(of).collect();
    match records.is_empty() {
        true => format!("{} is {}", change.id, change.head.phase),
        false => format!("{} in {}", records.join(", "), change.id),
    }
}

/// A store as a runner that may die sees it, see [`Crash::run`].
#[derive(Clone, Debug)]
pub struct Crashing<S> {
    pub(crate) store: S,
    pub(crate) fate: Arc<Fate>,
}

impl<S: Store> Backend for Crashing<S> {
    type Hold = S::Hold;
    type Lent = S::Lent;

    fn lends(&self) -> bool {
        self.store.lends()
    }
    async fn lend(&self, limit: Duration) -> Result<(Work, S::Lent)> {
        self.store.lend(limit).await
    }
    fn back(&self, lent: S::Lent) -> Result<S::Hold, S::Lent> {
        self.store.back(lent)
    }
    async fn roll_back(&self, hold: S::Hold) -> Result<bool> {
        self.store.roll_back(hold).await
    }
    async fn cut_off(&self, lent: S::Lent) -> Result<bool> {
        self.store.cut_off(lent).await
    }

    async fn append(&self, hold: Option<S::Hold>, change: &Change) -> Result<Appended<S::Hold>> {
        self.fate.is_there()?;
        let unwritten = &self.fate.unwritten;
        if unwritten.load(Ordering::SeqCst) > 0 {
            unwritten.fetch_sub(1, Ordering::SeqCst);
            return Err(StoreError::Unavailable);
        }
        let fault = self.fate.moment();
        if fault.is_some() {
            *lock(&self.fate.what) = Some(told(change));
        }
        match fault {
            None => self.store.append(hold, change).await,
            Some(Fault::DieBefore) => self.fate.die().await,
            Some(Fault::DieAfter) => {
                _ = self.store.append(hold, change).await;
                self.fate.die().await
            }
            Some(Fault::NotWritten) => Err(StoreError::Unavailable),
            Some(Fault::NotConfirmed) => {
                _ = self.store.append(hold, change).await;
                Err(StoreError::Unavailable)
            }
        }
    }

    async fn is_written(&self, id: &str, write: Uuid) -> Result<bool> {
        self.fate.is_there()?;
        self.store.is_written(id, write).await
    }
    async fn load(&self, hold: Option<&mut S::Hold>, id: &str) -> Result<Option<Loaded>> {
        self.fate.is_there()?;
        self.fate.loads.fetch_add(1, Ordering::SeqCst);
        self.store.load(hold, id).await
    }
    async fn ends(&self, hold: Option<&mut S::Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        self.fate.is_there()?;
        self.store.ends(hold, ids).await
    }
    async fn plan(
        &self,
        hold: Option<&mut S::Hold>,
        fingerprint: &str,
    ) -> Result<Option<Arc<Plan>>> {
        self.fate.is_there()?;
        self.store.plan(hold, fingerprint).await
    }
    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        self.fate.is_there()?;
        *lock(&self.fate.runner) = Some(runner);
        self.store.register(runner, name, plans, schedules).await
    }
    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        self.fate.is_there()?;
        if self.fate.is_cut_off.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable);
        }
        let beat = self.store.beat(runner).await?;
        Ok(beat.map(|mut beat| {
            beat.now.0 -= self.fate.lag.load(Ordering::SeqCst);
            beat
        }))
    }
    async fn leave(&self, runner: Uuid) -> Result<()> {
        self.store.leave(runner).await
    }
    async fn claim(
        &self,
        runner: Uuid,
        dead: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, S::Hold)>> {
        self.fate.is_there()?;
        self.store.claim(runner, dead, except).await
    }
    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead: Duration,
        ignored: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<S::Hold>>> {
        self.fate.is_there()?;
        self.store
            .claim_stranger(runner, dead, ignored, except)
            .await
    }
    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        self.fate.is_there()?;
        self.store.prefer(plan).await
    }
    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        self.fate.is_there()?;
        self.store.is_later(fingerprint, than).await
    }
    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        self.fate.is_there()?;
        self.store.list(filter, tenant).await
    }
    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        self.store.times(id).await
    }
    async fn mode(&self) -> Result<Setting> {
        self.fate.is_there()?;
        self.store.mode().await
    }
    async fn set_mode(&self, mode: Mode, by: &Actor, reason: &str) -> Result<bool> {
        self.store.set_mode(mode, by, reason).await
    }
    fn changes(&self) -> Changes {
        self.store.changes()
    }
    async fn require_encryption(&self) -> Result<bool> {
        self.store.require_encryption().await
    }
    async fn troubled(&self, workflow: &str, after: &str) -> Result<Vec<Troubled>> {
        self.fate.is_there()?;
        self.store.troubled(workflow, after).await
    }
    async fn purge(
        &self,
        workflow: &str,
        older_than: Duration,
        tenant: Option<&str>,
        after: &str,
    ) -> Result<Option<(String, u64)>> {
        self.store.purge(workflow, older_than, tenant, after).await
    }
    async fn runners(&self, dead: Duration) -> Result<Vec<Sign>> {
        self.store.runners(dead).await
    }
    async fn schedules(&self, dead: Duration) -> Result<Vec<Entry>> {
        self.fate.is_there()?;
        self.store.schedules(dead).await
    }
    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
        self.fate.is_there()?;
        self.store.set_schedule(advance).await
    }
    async fn hold_schedule(&self, name: &str, by: &Actor, reason: Option<&str>) -> Result<bool> {
        self.store.hold_schedule(name, by, reason).await
    }
    async fn delete_schedule(&self, name: &str, dead: Duration) -> Result<bool> {
        self.store.delete_schedule(name, dead).await
    }
    fn rules(&self) -> &Rules {
        self.store.rules()
    }
    fn skip_to(&self, time: i64) {
        self.store.skip_to(time);
    }
}
