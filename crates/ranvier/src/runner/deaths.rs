//! A runner dies, or loses touch with the store, at every moment there is, and
//! another one goes on. Written for any store.

use super::{Flows, Runner};
use crate::client::{Client, End, Held, Outcome};
use crate::flow::{Flow, Workflow, node};
use crate::json::Json;
use crate::machine::decide::Said;
use crate::machine::plan::{Plan, Retry};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Beat, Change, Changes, Loaded, MemoryStore, Result, Store, StoreError, read};
use std::future::pending;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot};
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
const FAULTS: [Fault; 4] = [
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
}

impl Fate {
    /// The one of a runner that nothing happens to.
    pub(super) fn calm() -> Arc<Self> {
        Self::new(usize::MAX, Fault::DieBefore)
    }

    fn new(at: usize, fault: Fault) -> Arc<Self> {
        Arc::new(Self {
            at,
            fault,
            moments: AtomicUsize::new(0),
            dies: Notify::new(),
            runner: Mutex::default(),
            is_cut_off: AtomicBool::new(false),
        })
    }

    fn moment(&self) -> Option<Fault> {
        let moment = self.moments.fetch_add(1, Ordering::SeqCst);
        (moment == self.at).then_some(self.fault)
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

    async fn append(
        &self,
        hold: Option<S::Hold>,
        change: &Change,
    ) -> Result<Result<(), Option<S::Hold>>> {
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
        self.store.load(hold, id).await
    }
    async fn plan(&self, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        self.store.plan(fingerprint).await
    }
    async fn register(&self, runner: Uuid, name: &str, plans: &[Arc<Plan>]) -> Result<()> {
        *self.fate.runner.lock().unwrap() = Some(runner);
        self.store.register(runner, name, plans).await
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
    async fn claim(&self, runner: Uuid, dead: Duration) -> Result<Option<(Loaded, S::Hold)>> {
        self.store.claim(runner, dead).await
    }
    fn changes(&self) -> Changes {
        self.store.changes()
    }
    fn value_limit(&self) -> usize {
        self.store.value_limit()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Effect {
    step: &'static str,
    undo: bool,
    key: String,
    value: u32,
}

/// What really happened, whatever the journal says.
type World = Arc<Mutex<Vec<Effect>>>;

struct App {
    world: World,
    fate: Arc<Fate>,
}

impl App {
    async fn effect(&self, step: &'static str, undo: bool, key: &str, value: u32) {
        let fault = self.fate.moment();
        if fault == Some(Fault::DieBefore) {
            self.fate.die::<()>().await;
        }
        self.world.lock().unwrap().push(Effect {
            step,
            undo,
            key: key.to_owned(),
            value,
        });
        if fault == Some(Fault::DieAfter) {
            self.fate.die::<()>().await;
        }
    }
}

type Doing<T> = Pin<Box<dyn Future<Output = Result<T, Failure>> + Send>>;

fn does(step: &'static str) -> impl Fn(Cx<App>, u32) -> Doing<u32> {
    move |cx, value| {
        Box::pin(async move {
            let value = value + 1;
            cx.effect(step, false, cx.idempotency_key(), value).await;
            Ok(value)
        })
    }
}

fn undoes(step: &'static str) -> impl Fn(Cx<App>, u32, u32) -> Doing<()> {
    move |cx, _, value| {
        Box::pin(async move {
            cx.effect(step, true, cx.idempotency_key(), value).await;
            Ok(())
        })
    }
}

fn refuses(_: Cx<App>, _: u32) -> Doing<u32> {
    Box::pin(async { Err(Failure::refused("no")) })
}

type Begun = Flow<App, u32, u32, u32, node::Start>;
type Whole = Workflow<App, u32, u32>;

fn add_up<T>(sum: impl Fn(T) -> u32 + Copy + Send + 'static) -> impl Fn(Cx<App>, T) -> Doing<u32>
where
    T: Send + 'static,
{
    move |cx, values| {
        let value = sum(values);
        does("sum")(cx, value)
    }
}

/// Definitions; how many steps have to succeed; whether every step may be
/// repeated, so that no person is ever needed.
fn flows() -> Vec<(Whole, usize, bool)> {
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
    vec![
        (line, 3, false),
        (repeats, 0, true),
        (refused, 0, false),
        (instead, 2, false),
        (lanes, 5, false),
        (lane_refused, 0, false),
        (optional, 3, false),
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
async fn play<S: Store>(store: &S, workflow: &Whole, id: &str, fates: &[(usize, Fault)]) -> Played {
    let client = Client::new(store.clone());
    client.start(workflow, id, &1).await.unwrap();
    let world = World::default();
    let mut asked = 0;
    let mut moments = None;
    let last = (usize::MAX, Fault::DieBefore);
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
        let flows = Flows::new().with(workflow.clone());
        let runner = Runner::new(&Client::new(fated), app, flows);
        let (stop, stopped) = oneshot::channel::<()>();
        let running = tokio::spawn(runner.run(async { _ = stopped.await }));
        let ended = tokio::select! {
            end = to_its_end(&client, workflow, id, &world, &mut asked) => Some(end),
            () = fate.dies.notified() => None,
        };
        moments.get_or_insert_with(|| fate.moments.load(Ordering::SeqCst));
        if let Some(end) = ended {
            stop.send(()).unwrap();
            running.await.unwrap().unwrap();
            let loaded = store.load(None, id).await.unwrap().unwrap();
            assert_eq!(loaded.head.owner, None);
            return Played {
                end,
                world: world.lock().unwrap().clone(),
                asked,
                moments: moments.unwrap_or_default(),
            };
        }
        running.abort();
        _ = running.await;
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
    world: &World,
    asked: &mut usize,
) -> End<u32> {
    loop {
        let held = match client.wait(workflow, id).await.unwrap() {
            Outcome::Ended(end) => return end,
            Outcome::Held(held) => held,
            Outcome::Paused => panic!("nobody paused it"),
        };
        for Held { step, reason } in held {
            let loaded = client.store.load(None, id).await.unwrap().unwrap();
            let folded = read(&client.store, &loaded).await.unwrap();
            let Ok((undo, _)) = folded.state.settle(&folded.plan, &step, Said::RunAgain) else {
                continue;
            };
            // The step that is done instead does what the first one was to do.
            let effect = world
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|effect| effect.step == step && effect.undo == undo)
                .map(|effect| effect.value);
            let said = effect.map_or(Said::RunAgain, |value| {
                Said::Happened(Json::of(&value).unwrap())
            });
            *asked += 1;
            assert!(*asked < 20, "{step} waits again and again: {reason}");
            client.settle(id, &step, said, "I looked").await.unwrap();
        }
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
    let position = |step, undo| {
        effects
            .iter()
            .position(|effect| effect.step == step && effect.undo == undo)
    };
    let undone: Vec<_> = effects.iter().filter(|effect| effect.undo).collect();
    for undo in &undone {
        let did = position(undo.step, false);
        assert!(did.is_some() && did < position(undo.step, true), "{all:?}");
    }
    if let End::Completed(_) = played.end {
        let done = effects.len() - 2 * undone.len();
        assert_eq!(done, succeeds, "{name}: {all:?}");
    } else {
        assert_eq!(undone.len() * 2, effects.len(), "{name}: {all:?}");
        if name != "lane-refused" {
            let mut order: Vec<_> = undone.iter().map(|undo| undo.step).collect();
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

/// Every fault at every moment of every definition.
pub(crate) async fn one_fault<S: Store>(store: &S) -> usize {
    let mut plays = 0;
    for (workflow, succeeds, repeats) in flows() {
        let name = workflow.plan.name.clone();
        let calm = play(store, &workflow, &format!("{name}-calm"), &[]).await;
        assert_eq!(calm.asked, 0);
        check(&name, &calm, &calm, succeeds);
        for at in 0..calm.moments {
            for fault in FAULTS {
                let id = format!("{name}-{at}-{fault:?}");
                let played = play(store, &workflow, &id, &[(at, fault)]).await;
                check(&name, &calm, &played, succeeds);
                let lives = matches!(fault, Fault::NotWritten | Fault::NotConfirmed);
                if lives || repeats {
                    assert_eq!(played.asked, 0, "{id}: nobody has to be asked");
                }
                plays += 1;
            }
        }
    }
    plays
}

/// The second runner has a fate, too.
pub(crate) async fn two_faults<S: Store>(store: &S) -> usize {
    let mut plays = 0;
    for (workflow, succeeds, repeats) in flows() {
        let name = workflow.plan.name.clone();
        let calm = play(store, &workflow, &format!("{name}-calm2"), &[]).await;
        for first in 0..calm.moments {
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
                    let played = play(store, &workflow, &id, &fates).await;
                    check(&name, &calm, &played, succeeds);
                    assert!(
                        !repeats || played.asked == 0,
                        "{id}: nobody has to be asked"
                    );
                    plays += 1;
                }
            }
        }
    }
    plays
}

#[tokio::test(start_paused = true)]
async fn run_001_a_fault_at_every_moment() {
    let plays = one_fault(&MemoryStore::new()).await;
    assert!(plays > 200, "only {plays}");
}

#[tokio::test(start_paused = true)]
async fn run_001_two_faults_at_all_moments() {
    let plays = two_faults(&MemoryStore::new()).await;
    assert!(plays > 2000, "only {plays}");
}
