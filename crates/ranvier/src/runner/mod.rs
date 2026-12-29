//! Running executions.

#[cfg(test)]
pub(crate) mod alerts;
mod attempt;
#[cfg(test)]
pub(crate) mod deaths;
mod drive;
#[cfg(test)]
mod modes;
#[cfg(test)]
pub(crate) mod owners;
mod replace;
#[cfg(test)]
pub(crate) mod secrets;
#[cfg(test)]
mod streams;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod times;
#[cfg(test)]
mod upgrades;
#[cfg(test)]
mod waits;

use crate::caller::Caller;
use crate::client::{Client, Outcome, Prepared, StartError};
use crate::codec::{self, Seal};
#[cfg(feature = "schedule")]
use crate::cron::{Timed, schedules_of};
use crate::flow::{Code, StreamWorkflow, Workflow};
use crate::machine::adopt::Misfit;
use crate::machine::plan::{Kind, Node, Plan, Step, UndoKind};
use crate::machine::record::{Record, Time};
use crate::machine::state::Folded;
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::step::Data;
use crate::store::{
    self, Call, Change, Changed, Ends, Head, Loaded, Result, Store, StoreError, read,
};
use crate::stream::{self, Outlet, Running};
use crate::trouble::{Trouble, is_alert, tell};
use crate::upgrade::Known;
pub(crate) use attempt::is_in_a_step;
use drive::Drive;
use replace::Foreign;
pub use replace::{Handle, ReplaceError};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fmt;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use uuid::Uuid;

/// How often a runner gives a sign of life, and looks for what it did not hear.
pub(crate) const BEAT: Duration = Duration::from_secs(5);
/// Without a sign of life for this long, a runner is taken for dead.
pub(crate) const DEAD_AFTER: Duration = Duration::from_secs(30);
/// After this long without a confirmed sign of life, a runner begins no effect:
/// another one may soon take its executions over.
const BEGINS_UNTIL: Duration = Duration::from_secs(20);
/// For the last writes, when the process ends.
const LAST_WRITES: Duration = Duration::from_secs(10);

/// How long until a runner tries again to read what it could not read. Another
/// build may understand it.
const READ_AGAIN: Duration = Duration::from_secs(60);

/// A journal that was read, the ends of the executions it waits for, and the
/// code to go on with.
type Read<A> = (Folded, Ends, Arc<[Code<A>]>);

/// The definitions an application has. The runner and the checks before a
/// deployment take the same value, so that neither can know less than the other.
pub struct Flows<A> {
    all: HashMap<String, Known<A>>,
    /// The name of the one that tells of trouble.
    alert: Option<String>,
    #[cfg(feature = "schedule")]
    pub(crate) timed: Vec<Arc<Timed>>,
}

impl<A> Clone for Flows<A> {
    fn clone(&self) -> Self {
        Self {
            all: self.all.clone(),
            alert: self.alert.clone(),
            #[cfg(feature = "schedule")]
            timed: self.timed.clone(),
        }
    }
}

impl<A> Default for Flows<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A> fmt::Debug for Flows<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.all.values().map(|known| &known.plan.name))
            .finish()
    }
}

impl<A> Flows<A> {
    /// No definitions yet.
    pub fn new() -> Self {
        Self {
            all: HashMap::new(),
            alert: None,
            #[cfg(feature = "schedule")]
            timed: Vec::new(),
        }
    }

    /// Adds a workflow.
    ///
    /// # Panics
    ///
    /// If there is one with the same name.
    #[must_use]
    pub fn with<I: Data, O: Data>(self, workflow: Workflow<A, I, O>) -> Self {
        self.with_known(workflow.known())
    }

    /// Adds a workflow with a step that hands out items. Every runner of an
    /// application needs it: one that never has a consumer does the steps after
    /// the stream, or undoes those before it, if the process of the consumer is
    /// gone.
    ///
    /// # Panics
    ///
    /// If there is one with the same name.
    #[must_use]
    pub fn with_stream<I: Data, T: Send + 'static, O: Data>(
        self,
        workflow: StreamWorkflow<A, I, T, O>,
    ) -> Self {
        self.with_known(workflow.known())
    }

    /// Adds a workflow that is started whenever another execution fails, or a
    /// person has to look at it: to send a message, for example. This holds for
    /// every workflow in the store, whoever runs it.
    ///
    /// The store itself remembers whom nobody was told of. So it happens once,
    /// whichever process dies, and if no runner has such a workflow at the
    /// moment, it happens later. What happened before the store has seen this
    /// workflow for the first time is told to nobody, and neither is the trouble
    /// of these executions themselves.
    ///
    /// # Panics
    ///
    /// If there is one with the same name, or another one that does this.
    #[must_use]
    pub fn on_trouble<O: Data>(mut self, workflow: Workflow<A, Trouble, O>) -> Self {
        let name = workflow.plan.name.clone();
        let before = self.alert.replace(name);
        assert!(before.is_none(), "two workflows tell of trouble");
        self.with(workflow)
    }

    fn with_known(mut self, known: Known<A>) -> Self {
        let name = &known.plan.name;
        assert!(
            self.named(name).is_none(),
            "two workflows have the name {name:?}"
        );
        self.all.insert(known.plan.fingerprint(), known);
        self
    }

    pub(crate) fn named(&self, name: &str) -> Option<&Known<A>> {
        self.all.values().find(|known| known.plan.name == name)
    }

    /// In the order of their names.
    pub(crate) fn plans(&self) -> Vec<Arc<Plan>> {
        let mut plans: Vec<_> = self.all.values().map(|known| known.plan.clone()).collect();
        plans.sort_by(|one, other| one.name.cmp(&other.name));
        plans
    }

    #[cfg(not(feature = "schedule"))]
    fn schedules(&self) -> Vec<String> {
        Vec::new()
    }

    /// Puts one in the place of another. What there was before is given back.
    fn exchange(&mut self, old: &Plan, new: Known<A>) -> Self {
        let before = self.clone();
        self.all.remove(&old.fingerprint());
        self.all.insert(new.plan.fingerprint(), new);
        before
    }

    /// The longest time limit of an attempt that must not be repeated.
    fn longest_effect(&self) -> Duration {
        let of = |step: &Step| {
            let is_once = step.kind == Kind::Once || step.undo == Some(UndoKind::Once);
            let instead = step.instead.as_ref();
            let instead = instead.filter(|instead| instead.kind == Kind::Once);
            let main = is_once.then_some(step.policy.timeout);
            main.max(instead.map(|instead| instead.policy.timeout))
        };
        let plans = self.all.values().map(|known| &known.plan);
        let longest = plans.flat_map(|plan| plan.steps()).filter_map(of).max();
        longest.unwrap_or_default()
    }
}

/// Runs executions. Many processes can run the same ones on one store.
pub struct Runner<S: Store, A> {
    shared: Arc<Shared<S, A>>,
    locals: mpsc::Receiver<Start>,
}

impl<S: Store, A> fmt::Debug for Runner<S, A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Runner({})", self.shared.id)
    }
}

/// An execution that is to begin here.
struct Start {
    new: Prepared,
    tell: oneshot::Sender<Told>,
    outlet: Option<Outlet>,
}

/// What became of a start in this process.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    /// It began here.
    Begins,
    /// It is there already, or the store did not take it.
    Not,
    /// The store takes nothing new.
    NotAccepting,
    /// It takes only what is encrypted.
    NotSealed,
}

/// What all parts of a runner know.
pub(crate) struct Shared<S, A> {
    id: Uuid,
    pub(crate) store: S,
    app: Arc<A>,
    flows: Mutex<Flows<A>>,
    /// How often one of them was exchanged.
    exchanges: AtomicUsize,
    /// One replaces a definition at a time.
    replacing: tokio::sync::Mutex<()>,
    /// Whether the store knows which definitions this runner has.
    is_registered: AtomicBool,
    concurrency: AtomicUsize,
    grace: Mutex<Duration>,
    clock: Mutex<Clock>,
    /// The executions that are driven here, and the highest revision that was
    /// heard of.
    drives: Mutex<HashMap<String, watch::Sender<u64>>>,
    /// When the process began to end.
    stop: watch::Sender<Option<Instant>>,
    starts: mpsc::Sender<Start>,
    /// The store may have another mode.
    beat_now: Notify,
    /// It has another mode.
    pub(crate) mode_is_new: Notify,
    /// There may be executions to take over from another definition, or more
    /// room for all.
    strangers: Notify,
}

#[derive(Clone, Copy)]
struct Clock {
    /// The time of the store at a moment here.
    store: Time,
    at: Instant,
    /// When the last sign of life was sent that the store confirmed.
    confirmed: Option<Instant>,
    /// What the store took then.
    mode: Mode,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A step that is a transaction needs a store that has them.
fn check_store<S: Store>(store: &S, plan: &Plan) {
    assert!(
        store.lends() || !plan.steps().iter().any(|step| step.needs_sql()),
        "{:?} has a step that is a transaction, which this store does not have",
        plan.name
    );
}

fn warn_of(limit: Duration, longest: Duration) {
    tracing::warn!(
        ?limit,
        ?longest,
        "steps that take longer than the grace will wait for a person"
    );
}

impl<S, A> Shared<S, A> {
    fn set_concurrency(&self, limit: usize) {
        self.concurrency.store(limit.max(1), Ordering::SeqCst);
        self.strangers.notify_one();
    }
}

impl<S: Store, A> Shared<S, A> {
    fn flow(&self, fingerprint: &str) -> Option<Known<A>> {
        locked(&self.flows).all.get(fingerprint).cloned()
    }

    pub(crate) fn named(&self, workflow: &str) -> Option<Known<A>> {
        locked(&self.flows).named(workflow).cloned()
    }

    fn has_room(&self, drives: usize) -> bool {
        drives < self.concurrency.load(Ordering::SeqCst)
    }

    pub(crate) fn now(&self) -> Time {
        let clock = *locked(&self.clock);
        clock.store.after(clock.at.elapsed())
    }

    /// What the store takes, as far as it is known here.
    #[cfg(feature = "schedule")]
    pub(crate) fn mode(&self) -> Mode {
        locked(&self.clock).mode
    }

    #[cfg(feature = "schedule")]
    pub(crate) fn timed(&self) -> Vec<Arc<Timed>> {
        locked(&self.flows).timed.clone()
    }

    /// From now to a time of the store.
    pub(crate) fn until(&self, time: Time) -> Duration {
        Duration::from_millis(u64::try_from(time.0.saturating_sub(self.now().0)).unwrap_or(0))
    }

    /// Whether an effect may begin now.
    pub(crate) fn may_begin(&self) -> bool {
        let Clock {
            confirmed, mode, ..
        } = *locked(&self.clock);
        !self.stops()
            && mode != Mode::Stopped
            && confirmed.is_some_and(|confirmed| confirmed.elapsed() < BEGINS_UNTIL)
    }

    fn stops(&self) -> bool {
        self.stop.borrow().is_some()
    }

    async fn stop_begins(&self) {
        _ = self.stop.subscribe().wait_for(Option::is_some).await;
    }

    async fn grace_is_over(&self) {
        let mut stop = self.stop.subscribe();
        let since = stop
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|since| *since);
        let Some(since) = since else {
            return std::future::pending().await;
        };
        let grace = *locked(&self.grace);
        tokio::time::sleep_until(since + grace).await;
    }

    /// Asks again until the store answers.
    async fn until_it_answers<T, F: Future<Output = Result<T>>>(&self, ask: impl Fn() -> F) -> T {
        let mut pause = Duration::from_millis(100);
        loop {
            match ask().await {
                Ok(answer) => return answer,
                Err(error) => tracing::warn!(%error, "the store does not answer"),
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(BEAT);
        }
    }

    /// Tells the drive of an execution which revision there is. False if it is
    /// not driven here.
    fn heard(&self, id: &str, revision: u64) -> bool {
        let drives = locked(&self.drives);
        let Some(heard) = drives.get(id) else {
            return false;
        };
        heard.send_if_modified(|known| {
            let is_new = revision > *known;
            *known = revision.max(*known);
            is_new
        });
        true
    }

    /// Makes the values readable. To wait for a key service nothing stays
    /// locked: whoever writes first has the execution then.
    async fn open(&self, loaded: &mut Loaded, hold: &mut Option<S::Hold>) -> Result<()> {
        let mut open = pin!(codec::open(&self.store, loaded, None));
        let first = std::future::poll_fn(|cx| Poll::Ready(open.as_mut().poll(cx))).await;
        if let Poll::Ready(opened) = first {
            return opened;
        }
        drop(hold.take());
        open.await
    }

    async fn read(&self, mut hold: Option<&mut S::Hold>, loaded: &mut Loaded) -> Result<Read<A>> {
        let mut folded = read(&self.store, hold.as_deref_mut(), loaded).await?;
        let flow = self.flow(&folded.plan.fingerprint());
        let flow = flow.ok_or_else(|| StoreError::Corrupt("the row has another plan".into()))?;
        // That of the store may be without retries and time limits.
        folded.plan = flow.plan;
        let ends = self.ends(hold, &folded, loaded.seal.as_ref()).await?;
        Ok((folded, ends, flow.code))
    }

    /// The ends of the executions that this one waits for.
    async fn ends(
        &self,
        hold: Option<&mut S::Hold>,
        folded: &Folded,
        seal: Option<&Seal>,
    ) -> Result<Ends> {
        let awaited = folded.state.awaited(&folded.plan);
        if awaited.is_empty() {
            return Ok(Ends::default());
        }
        let mut ends = Ends::default();
        for mut ended in self.store.ends(hold, &awaited).await? {
            if let Some(seal) = seal {
                let own = seal.of_child(&ended.key);
                own.open_records(ended.number - 1, std::slice::from_mut(&mut ended.record))?;
            }
            if let Record::Ended(end) = ended.record {
                ends.0.insert(ended.id, end);
            }
        }
        Ok(ends)
    }

    /// Marks an execution that cannot go on here, so that it is not claimed
    /// again at once and people see it.
    async fn set_aside(
        &self,
        loaded: Loaded,
        hold: Option<S::Hold>,
        Misfit { step, why }: Misfit,
    ) -> Option<Time> {
        let wake_at = Some(self.now().after(READ_AGAIN));
        let step = Some(step).filter(|step| !step.is_empty());
        let head = Head {
            phase: Phase::Held,
            step: step.or_else(|| loaded.head.step.clone()),
            reason: Some(why),
            stands: true,
            wake_at,
            owner: None,
            ..loaded.head.clone()
        };
        let is_known = |head: &Head| (head.phase, head.step.clone(), head.reason.clone());
        let is_told = match loaded.records.first() {
            Some(Record::Started(started)) => is_alert(started),
            _ => false,
        };
        let troubles = !is_told && is_known(&head) != is_known(&loaded.head);
        let calls = if troubles {
            Call::Troubled
        } else {
            Call::Waiters
        };
        let change = Change {
            head,
            troubles,
            ..Change::of(loaded, Vec::new(), calls)
        };
        // Without this write it is tried again, which is no harm.
        _ = store::write(&self.store, hold, &change).await;
        wake_at
    }

    /// Leaves an execution alone for a moment: nobody can say what its values
    /// are. That is nothing for a person.
    async fn put_off(&self, loaded: Loaded, hold: Option<S::Hold>) -> Option<Time> {
        let mut change = Change::of(loaded, Vec::new(), Call::Nobody);
        change.head.wake_at = Some(self.now().after(BEAT));
        change.head.owner = None;
        _ = store::write(&self.store, hold, &change).await;
        change.head.wake_at
    }

    /// The same for one whose journal cannot be read.
    async fn unread(&self, loaded: Loaded, hold: Option<S::Hold>, why: StoreError) -> Option<Time> {
        if why == StoreError::Unavailable {
            return None;
        }
        tracing::error!(execution = loaded.id, %why, "an execution cannot go on");
        let why = Misfit::new("", why.to_string());
        self.set_aside(loaded, hold, why).await
    }

    /// One sign of life. The executions that belong to this runner although it
    /// does not drive them, and whether the store has another mode.
    async fn beat(&self) -> Result<(Vec<String>, bool)> {
        let sent = Instant::now();
        if !self.is_registered.load(Ordering::SeqCst) {
            self.register().await?;
        }
        let beat = match self.store.beat(self.id).await? {
            Some(beat) => beat,
            None => {
                self.register().await?;
                self.store
                    .beat(self.id)
                    .await?
                    .ok_or(StoreError::Unavailable)?
            }
        };
        let clock = Clock {
            store: beat.now,
            at: Instant::now(),
            confirmed: Some(sent),
            mode: beat.mode,
        };
        let before = std::mem::replace(&mut *locked(&self.clock), clock);
        let forgotten = beat
            .owned
            .into_iter()
            .filter(|(id, revision)| !self.heard(id, *revision));
        let forgotten = forgotten.map(|(id, _)| id).collect();
        let is_new = before.mode != beat.mode;
        if is_new {
            self.mode_is_new.notify_one();
        }
        Ok((forgotten, is_new))
    }

    async fn register(&self) -> Result<()> {
        let host = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME"));
        let name = format!("{}/{}", host.unwrap_or_default(), std::process::id());
        let (plans, schedules) = {
            let flows = locked(&self.flows);
            (flows.plans(), flows.schedules())
        };
        let register = self.store.register(self.id, &name, &plans, &schedules);
        register.await?;
        self.is_registered.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// Removes an execution from the list when its drive ends, however it ends.
struct Listed<S: Store, A> {
    shared: Arc<Shared<S, A>>,
    id: String,
}

impl<S: Store, A> Drop for Listed<S, A> {
    fn drop(&mut self) {
        locked(&self.shared.drives).remove(&self.id);
    }
}

impl<S: Store, A: Send + Sync + 'static> Runner<S, A> {
    /// A runner for these definitions. `app` is what the steps see as
    /// [`Cx`](crate::Cx).
    ///
    /// # Panics
    ///
    /// If a workflow has a step that is a transaction, and the store is not a
    /// database.
    pub fn new(client: &Client<S>, app: A, flows: Flows<A>) -> Self {
        for known in flows.all.values() {
            check_store(&client.store, &known.plan);
        }
        let (starts, locals) = mpsc::channel(1024);
        let shared = Shared {
            id: Uuid::new_v4(),
            store: client.store.clone(),
            app: Arc::new(app),
            grace: Mutex::new(flows.longest_effect()),
            flows: Mutex::new(flows),
            exchanges: AtomicUsize::new(0),
            replacing: tokio::sync::Mutex::default(),
            is_registered: AtomicBool::new(false),
            concurrency: AtomicUsize::new(100),
            clock: Mutex::new(Clock {
                store: Time(0),
                at: Instant::now(),
                confirmed: None,
                mode: Mode::Open,
            }),
            drives: Mutex::default(),
            stop: watch::Sender::new(None),
            starts,
            beat_now: Notify::new(),
            mode_is_new: Notify::new(),
            strangers: Notify::new(),
        };
        Self {
            shared: Arc::new(shared),
            locals,
        }
    }

    /// How many executions run at the same time, 100 if not set.
    #[must_use]
    pub fn concurrency(self, limit: usize) -> Self {
        self.shared.set_concurrency(limit);
        self
    }

    /// How long the end of the process waits for steps that are under way. If
    /// not set, as long as the longest time limit of an effect that must not be
    /// repeated: a step that is cut off waits for a person.
    #[must_use]
    pub fn grace(self, limit: Duration) -> Self {
        let longest = locked(&self.shared.flows).longest_effect();
        if limit < longest {
            warn_of(limit, longest);
        }
        *locked(&self.shared.grace) = limit;
        self
    }

    pub(crate) fn store(&self) -> &S {
        &self.shared.store
    }

    /// Whether its grace is shorter than what a step may take, and whether it
    /// tells nobody of trouble.
    pub(crate) fn weaknesses(&self) -> (bool, bool) {
        let flows = locked(&self.shared.flows);
        let grace = *locked(&self.shared.grace);
        (grace < flows.longest_effect(), flows.alert.is_none())
    }

    /// Starts executions that this runner runs itself, at once.
    pub fn local(&self) -> Local<S, A> {
        Local {
            client: Client::new(self.shared.store.clone()),
            shared: self.shared.clone(),
        }
    }

    /// Changes this runner while it runs.
    pub fn handle(&self) -> Handle<S, A> {
        Handle {
            shared: self.shared.clone(),
        }
    }

    /// Runs executions until `stop` is ready. Then it begins nothing more,
    /// writes the answers of the steps that are under way, and returns.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached at the beginning. Later the runner waits
    /// for it.
    pub async fn run(mut self, stop: impl Future<Output = ()> + Send) -> Result<()> {
        let shared = self.shared.clone();
        let mut changes = shared.store.changes();
        let (mut forgotten, _) = shared.beat().await?;

        let (tell, mut found) = mpsc::unbounded_channel();
        let mut beats = JoinSet::new();
        beats.spawn(beats_of(shared.clone(), tell));
        if locked(&shared.flows).alert.is_some() {
            beats.spawn(alerts_of(shared.clone()));
        }
        #[cfg(feature = "schedule")]
        if !shared.timed().is_empty() {
            beats.spawn(schedules_of(shared.clone()));
        }
        let mut drives: JoinSet<Option<Time>> = JoinSet::new();
        // When executions that were driven here have something to do again.
        let mut wakes = BinaryHeap::<Reverse<Time>>::new();
        let mut stop = std::pin::pin!(stop);
        let mut looks = true;
        // Strangers are rare, and to look for them costs more.
        let mut strangers_at = Instant::now();
        loop {
            for id in forgotten.drain(..) {
                self.take_back(&mut drives, id).await;
            }
            // What is offered although it is driven here still: an old attempt
            // is waited for, and the execution belongs to nobody.
            let mut except = Vec::new();
            while std::mem::take(&mut looks) && shared.has_room(drives.len()) && shared.may_begin()
            {
                looks = self.claim(&mut drives, &mut except).await;
                if !looks && strangers_at <= Instant::now() {
                    looks = self.claim_stranger(&mut drives, &mut except).await;
                    if !looks {
                        strangers_at = Instant::now() + BEAT;
                    }
                }
            }
            let now = shared.now();
            while wakes.peek().is_some_and(|Reverse(time)| *time <= now) {
                wakes.pop();
            }
            let pause = wakes
                .peek()
                .map_or(BEAT, |Reverse(time)| shared.until(*time).min(BEAT));
            tokio::select! {
                () = &mut stop => break,
                Some(ended) = drives.join_next() => {
                    if let Ok(Some(time)) = ended {
                        wakes.push(Reverse(time));
                    }
                    looks = true;
                }
                Some(start) = self.locals.recv(), if shared.has_room(drives.len()) => {
                    self.begin(&mut drives, start);
                }
                changed = changes.recv() => {
                    looks = match changed {
                        Ok(Changed::One { id, revision, calls }) => {
                            !shared.heard(&id, revision) && calls == Call::Runners
                        }
                        Ok(Changed::Anything) => {
                            shared.beat_now.notify_one();
                            strangers_at = Instant::now();
                            true
                        }
                        Err(RecvError::Lagged(_)) => true,
                        Err(RecvError::Closed) => false,
                    };
                }
                () = shared.strangers.notified() => (strangers_at, looks) = (Instant::now(), true),
                Some(ids) = found.recv() => (forgotten, looks) = (ids, true),
                () = tokio::time::sleep(pause) => looks = true,
            }
        }

        shared.stop.send_replace(Some(Instant::now()));
        self.locals.close();
        // Whoever waits for these learns at once that they do not begin.
        while self.locals.recv().await.is_some() {}
        let limit = *locked(&shared.grace) + LAST_WRITES;
        let all = async { while drives.join_next().await.is_some() {} };
        if tokio::time::timeout(limit, all).await.is_err() {
            tracing::warn!("the store did not take the last answers in time");
        }
        shared.store.leave(shared.id).await
    }

    /// Lists an execution, so that nobody here takes it for forgotten.
    fn list(&self, id: &str, revision: u64) -> Option<(Listed<S, A>, watch::Receiver<u64>)> {
        let mut drives = locked(&self.shared.drives);
        if drives.contains_key(id) {
            return None;
        }
        let (heard, hears) = watch::channel(revision);
        drives.insert(id.to_owned(), heard);
        Some((
            Listed {
                shared: self.shared.clone(),
                id: id.to_owned(),
            },
            hears,
        ))
    }

    fn begin(&self, drives: &mut JoinSet<Option<Time>>, start: Start) {
        let Some((listed, hears)) = self.list(&start.new.id, 0) else {
            _ = start.tell.send(Told::Not);
            return;
        };
        if start.outlet.as_ref().is_some_and(Outlet::is_closed) {
            return; // Whoever opened it is gone already.
        }
        if let Some(drive) = Drive::new(&self.shared, start.new, hears, start.tell, start.outlet) {
            drives.spawn(async move {
                let wake_at = drive.run().await;
                drop(listed);
                wake_at
            });
        }
    }

    /// Takes the next execution. False if there is none.
    async fn claim(&self, drives: &mut JoinSet<Option<Time>>, except: &mut Vec<String>) -> bool {
        let store = &self.shared.store;
        match store.claim(self.shared.id, DEAD_AFTER, except).await {
            Ok(Some((loaded, hold))) => {
                let id = loaded.id.clone();
                if !self.go_on(drives, loaded, Some(hold)) {
                    except.push(id);
                }
                true
            }
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(%error, "cannot look for executions");
                false
            }
        }
    }

    /// Takes the next execution that began with another definition.
    async fn claim_stranger(
        &self,
        drives: &mut JoinSet<Option<Time>>,
        except: &mut Vec<String>,
    ) -> bool {
        match self.shared.stranger(except).await {
            Ok(Some(stranger)) => {
                let id = stranger.loaded.id.clone();
                if !self.adopt(drives, stranger) {
                    except.push(id);
                }
                true
            }
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(%error, "cannot look for executions of other definitions");
                false
            }
        }
    }

    /// An execution of this runner that it does not drive: a drive ended
    /// without giving it back.
    async fn take_back(&self, drives: &mut JoinSet<Option<Time>>, id: String) {
        let Ok(Some(loaded)) = self.shared.store.load(None, &id).await else {
            return;
        };
        if loaded.head.owner != Some(self.shared.id) {
            return;
        }
        if self.shared.flow(&loaded.head.plan).is_some() {
            self.go_on(drives, loaded, None);
        } else {
            let foreign = Foreign {
                loaded,
                hold: None,
                is_later: true,
            };
            self.adopt(drives, foreign);
        }
    }

    /// Goes on with an execution that has another definition. False if it is
    /// driven already.
    fn adopt(&self, drives: &mut JoinSet<Option<Time>>, mut foreign: Foreign<S>) -> bool {
        let Some((listed, hears)) = self.list(&foreign.loaded.id, foreign.loaded.revision) else {
            return false;
        };
        let shared = self.shared.clone();
        drives.spawn(async move {
            let opened = shared.open(&mut foreign.loaded, &mut foreign.hold).await;
            let read = match opened {
                Ok(()) => shared.read_foreign(&mut foreign).await,
                Err(StoreError::Unavailable) => {
                    let wake_at = shared.put_off(foreign.loaded, foreign.hold).await;
                    drop(listed);
                    return wake_at;
                }
                Err(error) => Err(error),
            };
            let Foreign { loaded, hold, .. } = foreign;
            let wake_at = match read {
                Ok(Ok((read, record))) => {
                    let drive = Drive::claimed(&shared, loaded, read, hold, hears);
                    drive.after(record).run().await
                }
                Ok(Err(misfit)) => {
                    let Misfit { step, why } = &misfit;
                    tracing::warn!(execution = loaded.id, step, why, "an execution waits");
                    shared.set_aside(loaded, hold, misfit).await
                }
                Err(error) => shared.unread(loaded, hold, error).await,
            };
            drop(listed);
            wake_at
        });
        true
    }

    /// Drives an execution that is in the store. False if it is driven already.
    fn go_on(
        &self,
        drives: &mut JoinSet<Option<Time>>,
        mut loaded: Loaded,
        mut hold: Option<S::Hold>,
    ) -> bool {
        // The definition may have been replaced since the store was asked.
        if self.shared.flow(&loaded.head.plan).is_none() {
            return false;
        }
        let Some((listed, hears)) = self.list(&loaded.id, loaded.revision) else {
            return false;
        };
        let shared = self.shared.clone();
        drives.spawn(async move {
            let read = match shared.open(&mut loaded, &mut hold).await {
                Ok(()) => shared.read(hold.as_mut(), &mut loaded).await,
                Err(StoreError::Unavailable) => {
                    let wake_at = shared.put_off(loaded, hold).await;
                    drop(listed);
                    return wake_at;
                }
                Err(error) => Err(error),
            };
            let wake_at = match read {
                Ok(read) => {
                    Drive::claimed(&shared, loaded, read, hold, hears)
                        .run()
                        .await
                }
                Err(error) => shared.unread(loaded, hold, error).await,
            };
            drop(listed);
            wake_at
        });
        true
    }
}

async fn beats_of<S: Store, A: Send + Sync + 'static>(
    shared: Arc<Shared<S, A>>,
    tell: mpsc::UnboundedSender<Vec<String>>,
) {
    loop {
        tokio::select! {
            () = tokio::time::sleep(BEAT) => {}
            () = shared.beat_now.notified() => {}
        }
        match shared.beat().await {
            Ok((forgotten, is_new)) if is_new || !forgotten.is_empty() => {
                _ = tell.send(forgotten);
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "a sign of life was not confirmed"),
        }
    }
}

/// Tells of the trouble of executions, at once and of what was missed.
async fn alerts_of<S: Store, A: Send + Sync + 'static>(shared: Arc<Shared<S, A>>) {
    let mut changes = shared.store.changes();
    loop {
        if shared.may_begin()
            && let Err(error) = shared.tell_of_all().await
        {
            tracing::warn!(%error, "cannot look for trouble that nobody was told of");
        }
        let trouble = async {
            loop {
                match changes.recv().await {
                    Ok(Changed::One { calls, .. }) if calls != Call::Troubled => {}
                    Ok(_) | Err(RecvError::Lagged(_)) => return,
                    Err(RecvError::Closed) => std::future::pending().await,
                }
            }
        };
        _ = tokio::time::timeout(BEAT, trouble).await;
    }
}

impl<S: Store, A> Shared<S, A> {
    async fn tell_of_all(&self) -> Result<()> {
        let mut after = String::new();
        loop {
            let alert = locked(&self.flows).alert.clone();
            let Some(Known { plan, .. }) = alert.and_then(|name| self.named(&name)) else {
                return Ok(());
            };
            let troubled = self.store.troubled(&plan.name, &after).await?;
            let Some(last) = troubled.last() else {
                return Ok(());
            };
            after.clone_from(&last.id);
            for one in troubled {
                let id = one.id.clone();
                if let Err(error) = tell(&self.store, &plan, one).await {
                    tracing::warn!(execution = id, %error, "cannot tell of its trouble yet");
                }
            }
        }
    }
}

/// Starts executions in the process that runs them, which saves the way
/// through the store. It is cheap to clone.
///
/// If the runner does not run yet, a start waits for it. If it has stopped or
/// was dropped, that is an error.
pub struct Local<S, A> {
    client: Client<S>,
    shared: Arc<Shared<S, A>>,
}

impl<S: Clone, A> Clone for Local<S, A> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            shared: self.shared.clone(),
        }
    }
}

impl<S, A> fmt::Debug for Local<S, A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Local")
    }
}

impl<S: Store, A: Send + Sync + 'static> Local<S, A> {
    /// The same in the name of this caller.
    #[must_use]
    pub fn by(&self, caller: Caller) -> Self {
        Self {
            client: self.client.by(caller),
            shared: self.shared.clone(),
        }
    }

    /// The same, and the caller means all tenants, see
    /// [`Client::across_tenants`].
    #[must_use]
    pub fn across_tenants(&self) -> Self {
        Self {
            client: self.client.across_tenants(),
            shared: self.shared.clone(),
        }
    }

    /// Starts an execution and waits for it. If there is one with this id and
    /// this input, only waits. The execution goes on if nobody waits any more.
    ///
    /// A step that waits for another execution keeps its own one running: if
    /// there are as many of these as the runner may run at the same time (see
    /// [`concurrency`](Runner::concurrency)), none of them ends.
    ///
    /// # Errors
    ///
    /// See [`StartError`].
    ///
    /// # Panics
    ///
    /// If the runner does not have this workflow.
    pub async fn run<I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<Outcome<O>, StartError> {
        let is_allowed = workflow.is_allowed(&self.client.caller, input);
        let new = self.client.prepare(&workflow.plan, id, input, is_allowed);
        let new = new.await?;
        if self.is_replaced(&workflow.plan) {
            self.client.write_start(new).await?;
            self.shared.strangers.notify_one();
            return Ok(self.client.wait(workflow, id).await?);
        }
        match self.begin(&new, None).await? {
            Told::Begins => {}
            // There is one already, or it is just beginning here.
            Told::Not => self.client.write_start(new).await?,
            Told::NotAccepting => {
                self.client
                    .turned_away(&new, StartError::NotAccepting)
                    .await?
            }
            Told::NotSealed => {
                self.client
                    .turned_away(&new, StartError::CodecRequired)
                    .await?
            }
        }
        Ok(self.client.wait(workflow, id).await?)
    }

    /// Starts an execution that hands out items, for a consumer in this process.
    /// Whoever drops the [`Running`] before the last item cancels the execution.
    /// The same happens when the process ends before it, after the
    /// [`grace`](Runner::grace), or dies.
    ///
    /// # Errors
    ///
    /// See [`StartError`]. A stream can be opened only once.
    ///
    /// # Panics
    ///
    /// If the runner does not have this workflow.
    pub async fn open<I: Data, T: Send + 'static, O: Data>(
        &self,
        workflow: &StreamWorkflow<A, I, T, O>,
        id: &str,
        input: &I,
    ) -> Result<Running<T, O>, StartError> {
        let is_allowed = workflow.is_allowed(&self.client.caller, input);
        let new = self.client.prepare(&workflow.plan, id, input, is_allowed);
        let new = new.await?;
        if self.is_replaced(&workflow.plan) {
            return Err(StartError::Replaced);
        }
        let nodes = &workflow.plan.nodes;
        let stream = workflow.plan.stream().map(|node| &nodes[node]);
        let Some(Node::Step(Step { policy, .. })) = stream else {
            unreachable!("its definition has a stream")
        };
        let (outlet, inlet) = stream::channel(policy.buffer);
        match self.begin(&new, Some(outlet)).await? {
            Told::Begins => {}
            told => {
                match told {
                    Told::NotAccepting => {
                        let why = StartError::NotAccepting;
                        self.client.turned_away(&new, why).await?;
                    }
                    Told::NotSealed => {
                        let why = StartError::CodecRequired;
                        self.client.turned_away(&new, why).await?;
                    }
                    _ => self.client.is_same(&new).await?,
                }
                return Err(StartError::AlreadyStarted);
            }
        }
        let name = workflow.plan.name.clone();
        Ok(Running::new(inlet, self.client.clone(), name, new.id))
    }

    /// Whether the runner has another definition by now.
    fn is_replaced(&self, plan: &Plan) -> bool {
        let known = self.shared.named(&plan.name);
        let known = known.unwrap_or_else(|| {
            panic!("the runner does not have the workflow {:?}", plan.name);
        });
        known.plan.fingerprint() != plan.fingerprint()
    }

    /// Lets the runner of this process begin it.
    async fn begin(&self, new: &Prepared, outlet: Option<Outlet>) -> Result<Told, StartError> {
        let (tell, told) = oneshot::channel();
        let start = Start {
            new: new.clone(),
            tell,
            outlet,
        };
        let sent = self.shared.starts.send(start).await;
        sent.map_err(|_| StartError::NotRunning)?;
        told.await.map_err(|_| StartError::NotRunning)
    }
}
