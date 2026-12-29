//! A runner dies, or loses touch with the store, at every moment there is, and
//! another one goes on. Written for any store.

use super::{Flows, Runner};
use crate::caller::Actor;
use crate::client::{Client, End, Held, Outcome};
use crate::flow::{Choice, Flow, Workflow, node};
use crate::look::{Filter, Offer, Summary};
use crate::machine::plan::{Plan, Retry};
use crate::mode::{Mode, Setting};
use crate::operate::Decision;
use crate::schedule::{Advance, Entry};
use crate::signal::{Answer, Signal, SignalError};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{
    Appended, Beat, Change, Changes, Ended, Loaded, MemoryStore, Result, Rules, Store, StoreError,
    Stranger, Troubled, Work,
};
use crate::upgrade::Upgrade;
use std::future::pending;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
use tokio::time::timeout;
use uuid::Uuid;

/// What goes wrong at a moment: a write to the journal, or an effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fault {
    DieBefore,
    DieAfter,
    /// The runner lives, but the store did not write and did not answer.
    NotWritten,
    /// The runner lives, and the store wrote and did not answer.
    NotConfirmed,
}
pub(super) const FAULTS: [Fault; 4] = [
    Fault::DieBefore,
    Fault::DieAfter,
    Fault::NotWritten,
    Fault::NotConfirmed,
];

/// What is to happen to one runner.
pub(super) struct Fate {
    at: usize,
    fault: Fault,
    moments: AtomicUsize,
    dies: Notify,
    pub(super) runner: Mutex<Option<Uuid>>,
    /// Its signs of life do not reach the store.
    pub(super) is_cut_off: AtomicBool,
    /// How often a journal was read.
    pub(super) loads: AtomicUsize,
    /// How many of the next writes are not written, without an answer.
    pub(super) unwritten: AtomicUsize,
}

impl Fate {
    /// The one of a runner that nothing happens to.
    pub(super) fn calm() -> Arc<Self> {
        Self::new(usize::MAX, Fault::DieBefore)
    }

    pub(super) fn new(at: usize, fault: Fault) -> Arc<Self> {
        Arc::new(Self {
            at,
            fault,
            moments: AtomicUsize::new(0),
            dies: Notify::new(),
            runner: Mutex::default(),
            is_cut_off: AtomicBool::new(false),
            loads: AtomicUsize::new(0),
            unwritten: AtomicUsize::new(0),
        })
    }

    fn moment(&self) -> Option<Fault> {
        let moment = self.moments.fetch_add(1, Ordering::SeqCst);
        (moment == self.at).then_some(self.fault)
    }

    /// Something that is no write.
    pub(super) async fn passes(&self) {
        if matches!(self.moment(), Some(Fault::DieBefore | Fault::DieAfter)) {
            self.die().await
        }
    }

    pub(super) async fn dies(&self) {
        self.dies.notified().await;
    }

    /// Whether what was to happen has happened.
    pub(super) fn is_past(&self) -> bool {
        self.moments.load(Ordering::SeqCst) > self.at
    }

    async fn die<T>(&self) -> T {
        self.dies.notify_one();
        pending().await
    }
}

/// The store as a runner with this fate sees it.
#[derive(Clone)]
pub(super) struct Fated<S> {
    pub(super) store: S,
    pub(super) fate: Arc<Fate>,
}

impl<S: Store> Backend for Fated<S> {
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
        let unwritten = &self.fate.unwritten;
        if unwritten.load(Ordering::SeqCst) > 0 {
            unwritten.fetch_sub(1, Ordering::SeqCst);
            return Err(StoreError::Unavailable);
        }
        match self.fate.moment() {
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
        self.store.is_written(id, write).await
    }
    async fn load(&self, hold: Option<&mut S::Hold>, id: &str) -> Result<Option<Loaded>> {
        self.fate.loads.fetch_add(1, Ordering::SeqCst);
        self.store.load(hold, id).await
    }
    async fn ends(&self, hold: Option<&mut S::Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        self.store.ends(hold, ids).await
    }
    async fn plan(
        &self,
        hold: Option<&mut S::Hold>,
        fingerprint: &str,
    ) -> Result<Option<Arc<Plan>>> {
        self.store.plan(hold, fingerprint).await
    }
    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        *self.fate.runner.lock().unwrap() = Some(runner);
        self.store.register(runner, name, plans, schedules).await
    }
    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        if self.fate.is_cut_off.load(Ordering::SeqCst) {
            return Err(StoreError::Unavailable);
        }
        self.store.beat(runner).await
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
        self.store.claim(runner, dead, except).await
    }
    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead: Duration,
        ignored: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<S::Hold>>> {
        self.store
            .claim_stranger(runner, dead, ignored, except)
            .await
    }
    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        self.store.prefer(plan).await
    }
    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        self.store.is_later(fingerprint, than).await
    }
    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        self.store.list(filter, tenant).await
    }
    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        self.store.times(id).await
    }
    async fn mode(&self) -> Result<Setting> {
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
    async fn schedules(&self, dead: Duration) -> Result<Vec<Entry>> {
        self.store.schedules(dead).await
    }
    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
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
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Effect {
    /// Its place in the order of all effects.
    pub(crate) at: i64,
    pub(crate) step: String,
    pub(crate) undo: bool,
    pub(crate) key: String,
    pub(crate) value: u32,
}

/// What really happened, whatever the journal says.
#[derive(Default)]
pub(crate) struct World {
    effects: Mutex<Vec<Effect>>,
    count: AtomicI64,
    /// The first step gives a list of three.
    lists: bool,
    /// The first step gives a text in the version that asks a person.
    texts: bool,
    /// The effects of SQL are in a table.
    #[cfg(feature = "postgres")]
    pub(crate) table: Option<crate::store::EffectTable>,
}

impl World {
    async fn all(&self, _execution: &str) -> Vec<Effect> {
        #[allow(unused_mut)]
        let mut all = self.effects.lock().unwrap().clone();
        #[cfg(feature = "postgres")]
        if let Some(table) = &self.table {
            all.extend(table.effects(_execution).await);
        }
        all.sort_by_key(|effect| effect.at);
        all
    }
}

pub(crate) struct App {
    pub(crate) world: Arc<World>,
    fate: Arc<Fate>,
}

impl App {
    /// Does something that may go wrong before and after it.
    pub(crate) async fn effect(
        &self,
        step: &str,
        undo: bool,
        key: &str,
        value: u32,
        act: impl AsyncFnOnce(&Effect) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let fault = self.fate.moment();
        if fault == Some(Fault::DieBefore) {
            self.fate.die::<()>().await;
        }
        let effect = Effect {
            at: self.world.count.fetch_add(1, Ordering::SeqCst),
            step: step.to_owned(),
            undo,
            key: key.to_owned(),
            value,
        };
        act(&effect).await?;
        if fault == Some(Fault::DieAfter) {
            self.fate.die::<()>().await;
        }
        Ok(())
    }

    async fn outside(&self, step: &str, undo: bool, key: &str, value: u32) -> Result<(), Failure> {
        let act = async |effect: &Effect| {
            self.world.effects.lock().unwrap().push(effect.clone());
            Ok(())
        };
        self.effect(step, undo, key, value, act).await
    }
}

pub(crate) type Doing<T> = Pin<Box<dyn Future<Output = Result<T, Failure>> + Send>>;

pub(crate) fn does(step: &'static str) -> impl Fn(Cx<App>, u32) -> Doing<u32> {
    move |cx, value| {
        Box::pin(async move {
            let value = value + 1;
            cx.outside(step, false, cx.idempotency_key(), value).await?;
            Ok(value)
        })
    }
}

pub(crate) fn undoes(step: &'static str) -> impl Fn(Cx<App>, u32, u32) -> Doing<()> {
    move |cx, _, value| {
        Box::pin(async move { cx.outside(step, true, cx.idempotency_key(), value).await })
    }
}

pub(crate) fn refuses(_: Cx<App>, _: u32) -> Doing<u32> {
    Box::pin(async { Err(Failure::refused("no")) })
}

pub(crate) type Begun = Flow<App, u32, u32, u32, node::Start>;
pub(crate) type Whole = Workflow<App, u32, u32>;

fn add_up<T>(sum: impl Fn(T) -> u32 + Copy + Send + 'static) -> impl Fn(Cx<App>, T) -> Doing<u32>
where
    T: Send + 'static,
{
    move |cx, values| {
        let value = sum(values);
        does("sum")(cx, value)
    }
}

pub(crate) struct Case {
    pub(crate) workflow: Whole,
    /// How many effects are there if it succeeds.
    succeeds: usize,
    /// Every step may be repeated, so that no person is ever needed.
    repeats: bool,
    /// What one of its steps starts.
    child: Option<Whole>,
    /// The next version, which every runner after the first one has.
    later: Option<Whole>,
}

pub(crate) fn case(workflow: Whole, succeeds: usize, repeats: bool) -> Case {
    Case {
        workflow,
        succeeds,
        repeats,
        child: None,
        later: None,
    }
}

impl Case {
    pub(crate) fn with(self, child: Whole) -> Self {
        Self {
            child: Some(child),
            ..self
        }
    }

    pub(crate) fn then(self, later: Whole) -> Self {
        Self {
            later: Some(later),
            ..self
        }
    }
}

/// It is sent before the first runner runs.
const GO: Signal<u32> = Signal::new("go");

/// One lane for every item.
fn list(count: u32) -> impl Fn(Cx<App>, u32) -> Doing<Vec<u32>> {
    move |cx, value| {
        Box::pin(async move {
            let key = cx.idempotency_key();
            cx.outside("a", false, key, value).await?;
            Ok((0..count).collect())
        })
    }
}

/// A lane whose steps have their addresses for names. The value says which one
/// it is.
fn of_a_list(refuses_at: Option<u32>) -> Whole {
    let x = |cx: Cx<App>, value| -> Doing<u32> {
        Box::pin(async move {
            let step = format!("e/{value}/x");
            cx.outside(&step, false, cx.idempotency_key(), value)
                .await?;
            Ok(value)
        })
    };
    let undo_x = |cx: Cx<App>, _, value| -> Doing<()> {
        Box::pin(async move {
            let step = format!("e/{value}/x");
            cx.outside(&step, true, cx.idempotency_key(), value).await
        })
    };
    let y = move |cx: Cx<App>, value| -> Doing<u32> {
        Box::pin(async move {
            if Some(value) == refuses_at {
                return Err(Failure::refused("no"));
            }
            let step = format!("e/{value}/y");
            cx.outside(&step, false, cx.idempotency_key(), value)
                .await?;
            Ok(value)
        })
    };
    let undo_y = |cx: Cx<App>, _, value| -> Doing<()> {
        Box::pin(async move {
            let step = format!("e/{value}/y");
            cx.outside(&step, true, cx.idempotency_key(), value).await
        })
    };
    Begun::new("one")
        .step("x", x)
        .undo(undo_x)
        .step("y", y)
        .undo(undo_y)
        .build()
}

/// A workflow, and its next version with another type, a step less, and a step
/// more. Both have the same effects.
fn two_versions(name: &'static str, last: fn(Cx<App>, u32) -> Doing<u32>) -> (Whole, Whole) {
    let nothing = |_, value| -> Doing<u32> { Box::pin(async move { Ok(value) }) };
    let one = Begun::new(name)
        .step("a", does("a"))
        .undo(undoes("a"))
        .step("b", does("b"))
        .undo(undoes("b"))
        .step("gone", nothing)
        .step("c", does("c"))
        .undo(undoes("c"))
        .step("d", last)
        .build();
    let two = Begun::new(name)
        .version("2")
        .step("a", |cx, value| -> Doing<String> {
            Box::pin(async move { Ok(does("a")(cx, value).await?.to_string()) })
        })
        .undo(|cx, value, text: String| undoes("a")(cx, value, text.parse().unwrap()))
        .step("b", |cx, text: String| does("b")(cx, text.parse().unwrap()))
        .undo(|cx, _, value| undoes("b")(cx, 0, value))
        .step("new", nothing)
        .step("c", does("c"))
        .undo(undoes("c"))
        .step("d", last)
        .upgrade(
            Upgrade::from("1")
                .value("a", |value: u32| Ok(value.to_string()))
                .removed("gone")
                .inserted("new", |value: u32| Ok(value)),
        )
        .build();
    (one, two)
}

pub(crate) fn cases() -> Vec<Case> {
    let line = Begun::new("line")
        .step("a", does("a"))
        .undo(undoes("a"))
        .step("b", does("b"))
        .repeatable()
        .retry(Retry::attempts(3))
        .step("c", does("c"))
        .build();
    let repeats = Begun::new("repeats")
        .step("a", does("a"))
        .repeatable()
        .retry(Retry::attempts(3))
        .undo_repeatable(undoes("a"))
        .step("b", does("b"))
        .repeatable()
        .retry(Retry::attempts(3))
        .undo_repeatable(undoes("b"))
        .step("c", refuses)
        .repeatable()
        .build();
    let refused = Begun::new("refused")
        .step("a", does("a"))
        .undo(undoes("a"))
        .step("b", does("b"))
        .undo_repeatable(undoes("b"))
        .step("c", refuses)
        .build();
    let instead = Begun::new("instead")
        .step("a", refuses)
        .undo(undoes("a"))
        .or_else("other", does("other"))
        .step("b", does("b"))
        .build();
    let lane = |name, step, address| {
        Begun::new(name)
            .step(step, does(address))
            .undo(undoes(address))
    };
    let lanes = Begun::new("lanes")
        .step("a", does("a"))
        .all(
            "l",
            (
                lane("x", "x1", "l/x/x1").step("x2", does("l/x/x2")).build(),
                lane("y", "y1", "l/y/y1").build(),
            ),
        )
        .step("sum", add_up(|(x, y): (u32, u32)| x + y))
        .build();
    let lane_refused = Begun::new("lane-refused")
        .step("a", does("a"))
        .undo(undoes("a"))
        .all(
            "l",
            (
                lane("x", "x1", "l/x/x1").step("x2", refuses).build(),
                lane("y", "y1", "l/y/y1").build(),
            ),
        )
        .step("sum", add_up(|(x, y): (u32, u32)| x + y))
        .build();
    let optional = Begun::new("optional")
        .step("a", does("a"))
        .all(
            "l",
            (
                lane("x", "x1", "l/x/x1")
                    .step("x2", refuses)
                    .build()
                    .optional(),
                Begun::new("y").step("y1", does("l/y/y1")).build(),
            ),
        )
        .step(
            "sum",
            add_up(|(x, y): (Result<u32, crate::flow::Refusal>, u32)| x.unwrap_or(100) + y),
        )
        .build();
    let of_list = |name, refuses_at| {
        Begun::new(name)
            .step("a", list(3))
            .undo(|cx, input, _: Vec<u32>| undoes("a")(cx, input, input))
            .each("e", 2, of_a_list(refuses_at))
            .step("sum", add_up(|values: Vec<u32>| values.iter().sum()))
            .build()
    };
    let waits = Begun::new("waits")
        .step("a", does("a"))
        .undo(undoes("a"))
        .sleep("s", Duration::from_millis(20))
        .wait_for(&GO, Duration::from_secs(3600))
        .step(
            "sum",
            add_up(|(value, answer): (u32, Option<Answer<u32>>)| value + answer.unwrap().value),
        )
        .build();
    let choice = Choice::when(
        |value: &u32| *value > 1,
        lane("more", "k", "which/more/k").build(),
    )
    .otherwise(Begun::new("less").build());
    let chooses = Begun::new("chooses")
        .step("a", does("a"))
        .undo(undoes("a"))
        .choose("which", choice)
        .step("z", refuses)
        .build();
    // The step that waits for it has the name of the step in it: the effect is
    // done there and undone here.
    let child = Begun::new("child").step("c", does("c")).build();
    let parent = |name| {
        Begun::new(name)
            .step("a", does("a"))
            .undo(undoes("a"))
            .child("c", &child)
            .undo(undoes("c"))
    };
    let starts = parent("starts").step("d", does("d")).build();
    let takes_back = parent("takes-back").step("d", refuses).build();
    let fails = Begun::new("child")
        .step("c", does("c"))
        .undo(undoes("c"))
        .step("e", refuses)
        .build();
    let child_refused = Begun::new("child-refused")
        .step("a", does("a"))
        .undo(undoes("a"))
        .child("c", &fails)
        .step("d", does("d"))
        .build();
    let (one, two) = two_versions("versions", |cx, value| does("d")(cx, value));
    let (one_refused, two_refused) = two_versions("versions-refused", refuses);
    vec![
        case(one, 4, false).then(two),
        case(one_refused, 0, false).then(two_refused),
        case(line, 3, false),
        case(repeats, 0, true),
        case(refused, 0, false),
        case(instead, 2, false),
        case(lanes, 5, false),
        case(lane_refused, 0, false),
        case(optional, 3, false),
        case(of_list("list", None), 8, false),
        case(of_list("lane-of-list-refused", Some(1)), 0, false),
        case(waits, 2, false),
        case(chooses, 0, false),
        case(starts, 3, false).with(child.clone()),
        case(takes_back, 0, false).with(child),
        case(child_refused, 0, false).with(fails),
    ]
}

struct Played {
    end: End<u32>,
    world: Vec<Effect>,
    /// How often a person was asked.
    asked: usize,
    /// How many moments the first runner had.
    moments: usize,
}

/// Runs an execution. Every runner has its fate, and the last one has none.
async fn play<S: Store>(
    store: &S,
    world: Arc<World>,
    case: &Case,
    id: &str,
    fates: &[(usize, Fault)],
) -> Played {
    let client = Client::new(store.clone());
    let workflow = &case.workflow;
    client.start(workflow, id, &1).await.unwrap();
    match client.signal(id, &GO, &5).await {
        Ok(()) | Err(SignalError::NoSuchSignal) => {}
        Err(error) => panic!("{error}"),
    }
    let mut asked = 0;
    let mut moments = None;
    let last = (usize::MAX, Fault::DieBefore);
    let mut offered = workflow;
    for &(at, fault) in fates.iter().chain([&last]) {
        let fate = Fate::new(at, fault);
        let fated = Fated {
            store: store.clone(),
            fate: fate.clone(),
        };
        let app = App {
            world: world.clone(),
            fate: fate.clone(),
        };
        let mut flows = Flows::new().with(offered.clone());
        offered = case.later.as_ref().unwrap_or(offered);
        if let Some(child) = &case.child {
            flows = flows.with(child.clone());
        }
        let runner = Runner::new(&Client::new(fated), app, flows);
        let (stop, stopped) = oneshot::channel::<()>();
        let mut running = tokio::spawn(runner.run(async { _ = stopped.await }));
        let ended = tokio::select! {
            end = to_its_end(&client, workflow, id, &world, &mut asked) => Some(end),
            () = fate.dies.notified() => None,
        };
        moments.get_or_insert_with(|| fate.moments.load(Ordering::SeqCst));
        if let Some(end) = ended {
            stop.send(()).unwrap();
            tokio::select! {
                stopped = &mut running => stopped.unwrap().unwrap(),
                // It died right after it wrote the end.
                () = fate.dies.notified() => running.abort(),
            }
            let loaded = store.load(None, id).await.unwrap().unwrap();
            assert_eq!(loaded.head.owner, None);
            return Played {
                end,
                world: world.all(id).await,
                asked,
                moments: moments.unwrap_or_default(),
            };
        }
        running.abort();
        _ = running.await;
        // A connection that it had gives back its locks in a moment.
        tokio::time::sleep(Duration::from_millis(20)).await;
        // Nobody has to wait until the dead runner is taken for dead.
        let dead = fate.runner.lock().unwrap().expect("it was registered");
        store.leave(dead).await.unwrap();
    }
    unreachable!("the last runner does not die")
}

/// Waits for the end, and answers truthfully where a person is asked.
async fn to_its_end<S: Store>(
    client: &Client<S>,
    workflow: &Whole,
    id: &str,
    world: &Arc<World>,
    asked: &mut usize,
) -> End<u32> {
    let a_while = Duration::from_millis(50);
    loop {
        match timeout(a_while, client.wait(workflow, id)).await {
            Ok(Ok(Outcome::Ended(end))) => return end,
            Ok(Ok(Outcome::Held(held))) => settle(client, (id, id), held, world, asked).await,
            Ok(other) => panic!("{other:?}"),
            // Nobody has to look at the parent if it is the child that waits.
            Err(_) => {
                let awaited = client.explain(id).await.unwrap().awaited;
                for child in awaited.into_iter().filter_map(|step| step.execution) {
                    let waits = client.wait_for::<u32>("child", &child);
                    if let Ok(Ok(Outcome::Held(held))) = timeout(a_while, waits).await {
                        settle(client, (id, &child), held, world, asked).await;
                    }
                }
            }
        }
    }
}

/// Answers for the execution `id`, which `root` or a step of it started.
async fn settle<S: Store>(
    client: &Client<S>,
    (root, id): (&str, &str),
    held: Vec<Held>,
    world: &Arc<World>,
    asked: &mut usize,
) {
    for Held { step, reason } in held {
        let offers = client.explain(id).await.unwrap().offers;
        let again =
            |offer: &&Offer| offer.step.as_ref() == Some(&step) && offer.action == "run_again";
        let Some(undo) = offers.iter().find(again).map(|offer| offer.undo) else {
            assert!(!reason.contains("definition"), "{id} at {step}: {reason}");
            continue;
        };
        // The step that is done instead does what the first one was to do.
        let effect = world
            .all(root)
            .await
            .iter()
            .rev()
            .find(|effect| effect.step == step && effect.undo == undo)
            .map(|effect| effect.value);
        // The list is not in the effect.
        let value = |value: u32| match (step.as_str(), world.lists) {
            ("a", true) => (0..3).collect::<Vec<u32>>().into(),
            ("a", _) if world.texts => value.to_string().into(),
            _ => value.into(),
        };
        let said = effect.map_or(Decision::RunAgain, |effect| {
            Decision::Happened(value(effect))
        });
        *asked += 1;
        assert!(*asked < 20, "{step} waits again and again: {reason}");
        client.settle(id, &step, said).await.unwrap();
    }
}

/// What must hold whatever happened to the runners.
fn check(name: &str, calm: &Played, played: &Played, succeeds: usize) {
    assert_eq!(played.end, calm.end, "{name}");
    let all: Vec<_> = played.world.iter().collect();
    let mut effects: Vec<&Effect> = Vec::new();
    for &effect in &all {
        let same = |other: &&Effect| other.step == effect.step && other.undo == effect.undo;
        match effects.iter().find(|other| same(other)) {
            None => effects.push(effect),
            // Whoever takes the effect sees that it is the same one.
            Some(first) => assert!(
                first.key == effect.key && may_repeat(name, effect),
                "{name}: {} happened twice: {all:?}",
                effect.step
            ),
        }
    }
    let position = |step: &str, undo| {
        effects
            .iter()
            .position(|effect| effect.step == step && effect.undo == undo)
    };
    let undone: Vec<_> = effects.iter().filter(|effect| effect.undo).collect();
    for undo in &undone {
        let did = position(&undo.step, false);
        assert!(did.is_some() && did < position(&undo.step, true), "{all:?}");
    }
    if let End::Completed(_) = played.end {
        let done = effects.len() - 2 * undone.len();
        assert_eq!(done, succeeds, "{name}: {all:?}");
    } else {
        assert_eq!(undone.len() * 2, effects.len(), "{name}: {all:?}");
        // One that waits for a person does not stop those before it.
        if !name.starts_with("lane") && played.asked == 0 {
            let mut order: Vec<_> = undone.iter().map(|undo| &undo.step).collect();
            order.reverse();
            assert!(order.is_sorted(), "{name}: {all:?}");
        }
    }
}

fn may_repeat(name: &str, effect: &Effect) -> bool {
    match name {
        "repeats" => true,
        "line" => effect.step == "b",
        "refused" => effect.step == "b" && effect.undo,
        _ => false,
    }
}

/// Every fault at every moment.
pub(crate) async fn one_fault<S: Store>(
    store: &S,
    world: impl Fn() -> World,
    case: &Case,
) -> usize {
    let mut plays = 0;
    let (name, succeeds) = (&case.workflow.plan.name, case.succeeds);
    let play = async |id: &str, fates: &[_]| {
        let mut world = world();
        world.lists = name.contains("list");
        world.texts = name.starts_with("versions");
        play(store, Arc::new(world), case, id, fates).await
    };
    let calm = play(&format!("{name}-calm"), &[]).await;
    assert_eq!(calm.asked, 0);
    check(name, &calm, &calm, succeeds);
    for at in 0..calm.moments {
        for fault in FAULTS {
            let id = format!("{name}-{at}-{fault:?}");
            let played = play(&id, &[(at, fault)]).await;
            check(name, &calm, &played, succeeds);
            let lives = matches!(fault, Fault::NotWritten | Fault::NotConfirmed);
            if lives || case.repeats {
                assert_eq!(played.asked, 0, "{id}: nobody has to be asked");
            }
            plays += 1;
        }
    }
    plays
}

/// The second runner has a fate, too. Only every `step`th moment of the first.
pub(crate) async fn two_faults<S: Store>(
    store: &S,
    world: impl Fn() -> World,
    case: &Case,
    step: usize,
) -> usize {
    let mut plays = 0;
    let (name, succeeds) = (&case.workflow.plan.name, case.succeeds);
    let play = async |id: &str, fates: &[_]| {
        let mut world = world();
        world.lists = name.contains("list");
        world.texts = name.starts_with("versions");
        play(store, Arc::new(world), case, id, fates).await
    };
    let calm = play(&format!("{name}-calm2"), &[]).await;
    for first in (0..calm.moments).step_by(step) {
        for second in 0..calm.moments {
            for faults in [
                [Fault::DieBefore, Fault::DieBefore],
                [Fault::DieBefore, Fault::DieAfter],
                [Fault::DieAfter, Fault::DieBefore],
                [Fault::DieAfter, Fault::DieAfter],
                [Fault::DieAfter, Fault::NotConfirmed],
            ] {
                let id = format!("{name}-{first}-{second}-{faults:?}").replace(' ', "");
                let fates = [(first, faults[0]), (second, faults[1])];
                let played = play(&id, &fates).await;
                check(name, &calm, &played, succeeds);
                assert!(
                    !case.repeats || played.asked == 0,
                    "{id}: nobody has to be asked"
                );
                plays += 1;
            }
        }
    }
    plays
}

#[tokio::test(start_paused = true)]
async fn run_001_a_fault_at_every_moment() {
    let mut plays = 0;
    for case in cases() {
        plays += one_fault(&MemoryStore::new(), World::default, &case).await;
    }
    assert!(plays > 200, "only {plays}");
}

#[tokio::test(start_paused = true)]
async fn run_001_two_faults_at_all_moments() {
    let mut plays = 0;
    for case in cases() {
        plays += two_faults(&MemoryStore::new(), World::default, &case, 1).await;
    }
    assert!(plays > 2000, "only {plays}");
}
