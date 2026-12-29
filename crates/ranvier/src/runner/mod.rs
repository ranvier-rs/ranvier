//! Running executions.

mod attempt;
#[cfg(test)]
pub(crate) mod deaths;
mod drive;
#[cfg(test)]
mod streams;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits;

use crate::caller::Caller;
use crate::client::{Client, Outcome, Prepared, StartError};
use crate::flow::{Code, StreamWorkflow, Workflow};
use crate::machine::plan::{Kind, Node, Plan, Step, UndoKind};
use crate::machine::record::Time;
use crate::machine::state::Folded;
use crate::machine::view::Phase;
use crate::step::Data;
use crate::store::{Call, Change, Changed, Ends, Head, Loaded, Result, Store, StoreError, read};
use crate::stream::{self, Outlet, Running};
use drive::Drive;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use uuid::Uuid;

/// How often a runner gives a sign of life, and looks for what it did not hear.
const BEAT: Duration = Duration::from_secs(5);
/// Without a sign of life for this long, a runner is taken for dead.
const DEAD_AFTER: Duration = Duration::from_secs(30);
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
/// A definition and its code.
type Known<A> = (Arc<Plan>, Arc<[Code<A>]>);

/// The definitions an application has. The runner and the checks before a
/// deployment take the same value, so that neither can know less than the other.
pub struct Flows<A> {
    all: HashMap<String, Known<A>>,
}

impl<A> Clone for Flows<A> {
    fn clone(&self) -> Self {
        Self {
            all: self.all.clone(),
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
            .entries(self.all.values().map(|(plan, _)| &plan.name))
            .finish()
    }
}

impl<A> Flows<A> {
    /// No definitions yet.
    pub fn new() -> Self {
        Self {
            all: HashMap::new(),
        }
    }

    /// Adds a workflow.
    ///
    /// # Panics
    ///
    /// If there is one with the same name.
    #[must_use]
    pub fn with<I: Data, O: Data>(self, workflow: Workflow<A, I, O>) -> Self {
        self.with_plan(workflow.plan, workflow.code)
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
        self.with_plan(workflow.plan, workflow.code)
    }

    fn with_plan(mut self, plan: Arc<Plan>, code: Arc<[Code<A>]>) -> Self {
        let name = &plan.name;
        assert!(
            self.all.values().all(|(plan, _)| plan.name != *name),
            "two workflows have the name {name:?}"
        );
        self.all.insert(plan.fingerprint(), (plan, code));
        self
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
        let plans = self.all.values().map(|(plan, _)| plan);
        let longest = plans.flat_map(|plan| plan.steps()).filter_map(of).max();
        longest.unwrap_or_default()
    }
}

/// Runs executions. Many processes can run the same ones on one store.
pub struct Runner<S: Store, A> {
    shared: Arc<Shared<S, A>>,
    concurrency: usize,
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
    /// Whether it began here.
    tell: oneshot::Sender<bool>,
    outlet: Option<Outlet>,
}

/// What all parts of a runner know.
struct Shared<S, A> {
    id: Uuid,
    store: S,
    app: Arc<A>,
    flows: Flows<A>,
    grace: Mutex<Duration>,
    clock: Mutex<Clock>,
    /// The executions that are driven here, and the highest revision that was
    /// heard of.
    drives: Mutex<HashMap<String, watch::Sender<u64>>>,
    /// When the process began to end.
    stop: watch::Sender<Option<Instant>>,
    starts: mpsc::Sender<Start>,
}

#[derive(Clone, Copy)]
struct Clock {
    /// The time of the store at a moment here.
    store: Time,
    at: Instant,
    /// When the last sign of life was sent that the store confirmed.
    confirmed: Option<Instant>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<S: Store, A> Shared<S, A> {
    fn flow(&self, fingerprint: &str) -> Option<Known<A>> {
        self.flows.all.get(fingerprint).cloned()
    }

    fn now(&self) -> Time {
        let clock = *locked(&self.clock);
        clock.store.after(clock.at.elapsed())
    }

    /// From now to a time of the store.
    fn until(&self, time: Time) -> Duration {
        Duration::from_millis(u64::try_from(time.0.saturating_sub(self.now().0)).unwrap_or(0))
    }

    /// Whether an effect may begin now.
    fn may_begin(&self) -> bool {
        let confirmed = locked(&self.clock).confirmed;
        !self.stops() && confirmed.is_some_and(|confirmed| confirmed.elapsed() < BEGINS_UNTIL)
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

    async fn read(&self, mut hold: Option<&mut S::Hold>, loaded: &Loaded) -> Result<Read<A>> {
        let folded = read(&self.store, hold.as_deref_mut(), loaded).await?;
        let flow = self.flow(&folded.plan.fingerprint());
        let flow = flow.ok_or_else(|| StoreError::Corrupt("the row has another plan".into()))?;
        let ends = self.ends(hold, &folded).await?;
        Ok((folded, ends, flow.1))
    }

    /// The ends of the executions that this one waits for.
    async fn ends(&self, hold: Option<&mut S::Hold>, folded: &Folded) -> Result<Ends> {
        let awaited = folded.state.awaited(&folded.plan);
        if awaited.is_empty() {
            return Ok(Ends::default());
        }
        self.store.ends(hold, &awaited).await
    }

    /// Marks an execution whose journal cannot be read, so that it is not
    /// claimed again at once and people see it.
    async fn set_aside(
        &self,
        loaded: Loaded,
        hold: Option<S::Hold>,
        why: &StoreError,
    ) -> Option<Time> {
        tracing::error!(execution = loaded.id, %why, "an execution cannot go on");
        let wake_at = Some(self.now().after(READ_AGAIN));
        let change = Change {
            id: loaded.id,
            expect: loaded.revision,
            write: Uuid::new_v4(),
            records: Vec::new(),
            head: Head {
                phase: Phase::Held,
                reason: Some(why.to_string()),
                stands: true,
                wake_at,
                owner: None,
                ..loaded.head
            },
            calls: Call::Waiters,
            birth: None,
            beside: Vec::new(),
            wakes: None,
        };
        // Without this write it is tried again, which is no harm.
        _ = self.store.append(hold, &change).await;
        wake_at
    }

    /// One sign of life. The executions that belong to this runner although it
    /// does not drive them.
    async fn beat(&self) -> Result<Vec<String>> {
        let sent = Instant::now();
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
        *locked(&self.clock) = Clock {
            store: beat.now,
            at: Instant::now(),
            confirmed: Some(sent),
        };
        let forgotten = beat
            .owned
            .into_iter()
            .filter(|(id, revision)| !self.heard(id, *revision));
        Ok(forgotten.map(|(id, _)| id).collect())
    }

    async fn register(&self) -> Result<()> {
        let host = std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME"));
        let name = format!("{}/{}", host.unwrap_or_default(), std::process::id());
        let plans: Vec<_> = self
            .flows
            .all
            .values()
            .map(|(plan, _)| plan.clone())
            .collect();
        self.store.register(self.id, &name, &plans).await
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
        for (plan, _) in flows.all.values() {
            assert!(
                client.store.lends() || !plan.steps().iter().any(|step| step.needs_sql()),
                "{:?} has a step that is a transaction, which this store does not have",
                plan.name
            );
        }
        let (starts, locals) = mpsc::channel(1024);
        let shared = Shared {
            id: Uuid::new_v4(),
            store: client.store.clone(),
            app: Arc::new(app),
            grace: Mutex::new(flows.longest_effect()),
            flows,
            clock: Mutex::new(Clock {
                store: Time(0),
                at: Instant::now(),
                confirmed: None,
            }),
            drives: Mutex::default(),
            stop: watch::Sender::new(None),
            starts,
        };
        Self {
            shared: Arc::new(shared),
            concurrency: 100,
            locals,
        }
    }

    /// How many executions run at the same time, 100 if not set.
    #[must_use]
    pub fn concurrency(self, limit: usize) -> Self {
        Self {
            concurrency: limit.max(1),
            ..self
        }
    }

    /// How long the end of the process waits for steps that are under way. If
    /// not set, as long as the longest time limit of an effect that must not be
    /// repeated: a step that is cut off waits for a person.
    #[must_use]
    pub fn grace(self, limit: Duration) -> Self {
        let longest = self.shared.flows.longest_effect();
        if limit < longest {
            tracing::warn!(
                ?limit,
                ?longest,
                "steps that take longer than the grace will wait for a person"
            );
        }
        *locked(&self.shared.grace) = limit;
        self
    }

    /// Starts executions that this runner runs itself, at once.
    pub fn local(&self) -> Local<S, A> {
        Local {
            client: Client::new(self.shared.store.clone()),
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
        shared.register().await?;
        let mut forgotten = shared.beat().await?;

        let (tell, mut found) = mpsc::unbounded_channel();
        let mut beats = JoinSet::new();
        beats.spawn(beats_of(shared.clone(), tell));
        let mut drives: JoinSet<Option<Time>> = JoinSet::new();
        // When executions that were driven here have something to do again.
        let mut wakes = BinaryHeap::<Reverse<Time>>::new();
        let mut stop = std::pin::pin!(stop);
        let mut looks = true;
        loop {
            for id in forgotten.drain(..) {
                self.take_back(&mut drives, id).await;
            }
            // What is offered although it is driven here still: an old attempt
            // is waited for, and the execution belongs to nobody.
            let mut except = Vec::new();
            while std::mem::take(&mut looks)
                && drives.len() < self.concurrency
                && shared.may_begin()
            {
                looks = self.claim(&mut drives, &mut except).await;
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
                Some(start) = self.locals.recv(), if drives.len() < self.concurrency => {
                    self.begin(&mut drives, start);
                }
                changed = changes.recv() => {
                    looks = match changed {
                        Ok(Changed::One { id, revision, calls }) => {
                            !shared.heard(&id, revision) && calls == Call::Runners
                        }
                        Ok(Changed::Anything) | Err(RecvError::Lagged(_)) => true,
                        Err(RecvError::Closed) => false,
                    };
                }
                Some(ids) = found.recv() => forgotten = ids,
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
            _ = start.tell.send(false);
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

    /// An execution of this runner that it does not drive: a drive ended
    /// without giving it back.
    async fn take_back(&self, drives: &mut JoinSet<Option<Time>>, id: String) {
        let Ok(Some(loaded)) = self.shared.store.load(None, &id).await else {
            return;
        };
        if loaded.head.owner != Some(self.shared.id) {
            return;
        }
        self.go_on(drives, loaded, None);
    }

    /// Drives an execution that is in the store. False if it is driven already.
    fn go_on(
        &self,
        drives: &mut JoinSet<Option<Time>>,
        loaded: Loaded,
        mut hold: Option<S::Hold>,
    ) -> bool {
        let Some((listed, hears)) = self.list(&loaded.id, loaded.revision) else {
            return false;
        };
        let shared = self.shared.clone();
        drives.spawn(async move {
            let wake_at = match shared.read(hold.as_mut(), &loaded).await {
                Ok(read) => {
                    Drive::claimed(&shared, loaded, read, hold, hears)
                        .run()
                        .await
                }
                Err(StoreError::Unavailable) => None,
                Err(error) => shared.set_aside(loaded, hold, &error).await,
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
        tokio::time::sleep(BEAT).await;
        match shared.beat().await {
            Ok(forgotten) if !forgotten.is_empty() => _ = tell.send(forgotten),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "a sign of life was not confirmed"),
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
        let new = self.client.prepare(&workflow.plan, id, input)?;
        if !self.begin(&new, None).await? {
            // There is one already, or it is just beginning here.
            self.client.write_start(new).await?;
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
        let new = self.client.prepare(&workflow.plan, id, input)?;
        let nodes = &workflow.plan.nodes;
        let stream = workflow.plan.stream().map(|node| &nodes[node]);
        let Some(Node::Step(Step { policy, .. })) = stream else {
            unreachable!("its definition has a stream")
        };
        let (outlet, inlet) = stream::channel(policy.buffer);
        if !self.begin(&new, Some(outlet)).await? {
            self.client.is_same(&new).await?;
            return Err(StartError::AlreadyStarted);
        }
        let name = workflow.plan.name.clone();
        Ok(Running::new(inlet, self.client.clone(), name, new.id))
    }

    /// Lets the runner of this process begin it. False if it is there already.
    async fn begin(&self, new: &Prepared, outlet: Option<Outlet>) -> Result<bool, StartError> {
        assert!(
            self.shared.flow(&new.started.plan).is_some(),
            "the runner does not have the workflow {:?}",
            new.plan.name
        );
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
