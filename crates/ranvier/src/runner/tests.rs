//! The rules of `docs/spec/runner.md`, one after another.

use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Held, Outcome, StartError, Started};
use crate::flow::{Flow, Workflow, node};
use crate::machine::plan::Retry;
use crate::machine::record::{Record, Time};
use crate::machine::view::Phase;
use crate::step::{Cx, Failure, Stop};
use crate::store::backend::Backend;
use crate::store::{Call, Change, Head, Loaded, MemoryStore, Store, StoreError};
use crate::testing::{Crashing, Fate};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

pub(super) type Log = Arc<Mutex<Vec<String>>>;
pub(super) type Begun = Flow<Log, u32, u32, u32, node::Start>;
pub(super) type Whole = Workflow<Log, u32, u32>;

pub(super) fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

pub(super) fn say(cx: &Cx<Log>, what: impl Into<String>) {
    cx.lock().unwrap().push(what.into());
}

pub(super) fn said(log: &Log) -> String {
    log.lock().unwrap().join(", ")
}

pub(super) async fn add(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
    say(&cx, format!("add {value}"));
    Ok(value + 1)
}

pub(super) async fn refuse(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
    Err(Failure::refused("no"))
}

pub(super) async fn take_back(cx: Cx<Log>, value: u32, _: u32) -> Result<(), Failure> {
    say(&cx, format!("take back {value}"));
    Ok(())
}

/// Takes ten seconds and does not listen.
pub(super) async fn slowly(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
    say(&cx, "begin");
    sleep(seconds(10)).await;
    say(&cx, "end");
    Ok(value + 1)
}

/// Stops a second after it is asked to.
pub(super) async fn listen(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
    let stop = cx.stop_requested().await;
    say(&cx, format!("{stop:?}"));
    sleep(seconds(1)).await;
    Err(Failure::Interrupted)
}

pub(super) struct Running {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<(), StoreError>>,
}

impl Running {
    pub(super) async fn ends(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }

    /// The process is killed.
    pub(super) async fn dies(self) {
        self.task.abort();
        _ = self.task.await;
    }
}

pub(super) fn run<S: Store>(runner: Runner<S, Log>) -> Running {
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(runner.run(async { _ = stopped.await }));
    Running { stop, task }
}

/// A runner for one workflow.
pub(super) fn runner<S: Store>(store: &S, log: &Log, workflow: &Whole) -> Runner<S, Log> {
    let flows = Flows::new().with(workflow.clone());
    Runner::new(&Client::new(store.clone()), log.clone(), flows)
}

pub(super) async fn load<S: Store>(store: &S, id: &str) -> Loaded {
    store.load(None, id).await.unwrap().unwrap()
}

/// A store with a runner, and a client that has started the execution `e`.
async fn begin(workflow: &Whole) -> (Client<MemoryStore>, Log, Running) {
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(workflow, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, workflow));
    (client, log, running)
}

pub(super) fn held(step: &str, reason: &str) -> Outcome<u32> {
    Outcome::Held(vec![Held {
        step: step.into(),
        reason: reason.into(),
    }])
}

#[tokio::test(start_paused = true)]
async fn sta_001_a_start_can_be_repeated() {
    let workflow = Begun::new("w").step("a", add).build();
    let other = Begun::new("other").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let first = client.start(&workflow, "e", &1).await;
    assert_eq!(first, Ok(Started::New));
    let again = client.start(&workflow, "e", &1).await;
    assert_eq!(again, Ok(Started::Existing));
    assert_eq!(load(&client.store, "e").await.revision, 1);
    let differs = client.start(&workflow, "e", &2).await;
    assert_eq!(differs, Err(StartError::InputDiffers));
    let taken = client.start(&other, "e", &1).await;
    assert_eq!(taken, Err(StartError::IdTaken));
    let bad = client.start(&workflow, "a b", &1).await;
    assert_eq!(bad, Err(StartError::BadId));

    type Map = std::collections::BTreeMap<String, u32>;
    type AnyOrder = std::collections::HashMap<String, u32>;
    let ordered = Flow::<Log, Map, _, _, _>::new("map").build();
    let any = Flow::<Log, AnyOrder, _, _, _>::new("map").build();
    let keys = || (0..20).map(|key| (key.to_string(), key));
    client
        .start(&ordered, "m", &keys().collect())
        .await
        .unwrap();
    client.start(&any, "m", &keys().collect()).await.unwrap();

    let text = Flow::<Log, String, _, _, _>::new("text").build();
    let limit = client.store.value_limit() - 2;
    let start = async |length| client.start(&text, "t", &"x".repeat(length)).await;
    assert_eq!(start(limit + 1).await, Err(StartError::TooLarge));
    start(limit).await.unwrap();

    type Unwritable = std::collections::HashMap<Vec<u8>, u8>;
    let unwritable = Flow::<Log, Unwritable, _, _, _>::new("bad").build();
    let bad = client.start(&unwritable, "b", &[(vec![1], 1)].into()).await;
    assert_eq!(bad, Err(StartError::BadInput));
}

#[tokio::test(start_paused = true)]
async fn sta_002_a_client_of_a_tenant_sees_only_its_own() {
    let workflow = Begun::new("w").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let of = |tenant: &str| {
        let mut caller = Caller::new("kim");
        caller.tenant = Some(tenant.into());
        client.by(caller)
    };
    of("t1").start(&workflow, "e", &1).await.unwrap();
    let not_there = Err(StoreError::NotFound.into());
    assert_eq!(
        of("t2").wait(&workflow, "e").await,
        Err(StoreError::NotFound)
    );
    assert_eq!(of("t2").cancel("e").await, not_there);
    assert_eq!(of("t2").pause("e").await, not_there);
    assert_eq!(of("t2").cancel("other").await, not_there);
    let taken = of("t2").start(&workflow, "e", &1).await;
    assert_eq!(taken, Err(StartError::IdTaken));
    assert_eq!(load(&client.store, "e").await.revision, 1);
    of("t1").pause("e").await.unwrap();
    client.cancel("e").await.unwrap();
    let log = Log::default();
    let running = run(runner(&client.store, &log, &workflow));
    let Outcome::Ended(End::Cancelled { by }) = of("t1").wait(&workflow, "e").await.unwrap() else {
        panic!("it was cancelled")
    };
    assert_eq!(
        (by.subject.as_str(), said(&log)),
        ("ranvier:system", String::new())
    );
    let other = Begun::new("other").build();
    assert_eq!(client.wait(&other, "e").await, Err(StoreError::NotFound));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sta_003_a_start_that_runs_here() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let store = MemoryStore::new();
    let log = Log::default();
    let runner = runner(&store, &log, &workflow);
    let local = runner.local();
    let running = run(runner);
    let (first, second, differs) = tokio::join!(
        local.run(&workflow, "e", &1),
        local.run(&workflow, "e", &1),
        async {
            sleep(seconds(1)).await;
            local.run(&workflow, "e", &2).await
        }
    );
    let ended = Outcome::Ended(End::Completed(2));
    let done = Ok(ended.clone());
    assert_eq!((&first, &second), (&done, &done));
    assert_eq!(differs, Err(StartError::InputDiffers));
    assert_eq!(local.run(&workflow, "e", &1).await, done);
    assert_eq!(said(&log), "begin, end");

    // Whoever started it does not have to stay.
    let gone = timeout(seconds(1), local.run(&workflow, "f", &1)).await;
    assert!(gone.is_err());
    let client = Client::new(store);
    assert_eq!(client.wait(&workflow, "f").await, Ok(ended));

    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sta_004_a_start_before_and_after_the_runner() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let (store, log) = (MemoryStore::new(), Log::default());
    let early = runner(&store, &log, &workflow);
    let local = early.local();
    let waiting = tokio::spawn({
        let (local, workflow) = (local.clone(), workflow.clone());
        async move { local.run(&workflow, "e", &1).await }
    });
    sleep(seconds(60)).await;
    assert!(!waiting.is_finished());
    assert!(store.load(None, "e").await.unwrap().is_none());
    let running = run(early);
    let done = Outcome::Ended(End::Completed(2));
    assert_eq!(waiting.await.unwrap(), Ok(done));
    running.ends().await;
    let late = local.run(&workflow, "f", &1).await;
    assert_eq!(late, Err(StartError::NotRunning));

    // One that never runs.
    let dropped = runner(&store, &log, &workflow);
    let local = dropped.local();
    let start = local.run(&workflow, "f", &1);
    let (start, ()) = tokio::join!(start, async { drop(dropped) });
    assert_eq!(start, Err(StartError::NotRunning));
    assert!(store.load(None, "f").await.unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn run_002_a_result_and_the_next_step_are_one_write() {
    let one = Begun::new("one").step("a", add).build();
    let three = Begun::new("three")
        .step("a", add)
        .step("b", add)
        .step("c", add)
        .build();
    for (workflow, writes) in [(one, 2), (three, 4)] {
        let (client, log, running) = begin(&workflow).await;
        client.wait(&workflow, "e").await.unwrap();
        assert_eq!(load(&client.store, "e").await.revision, writes + 1);
        running.ends().await;

        let runner = runner(&client.store, &log, &workflow);
        let local = runner.local();
        let running = run(runner);
        sleep(seconds(1)).await;
        local.run(&workflow, "l", &1).await.unwrap();
        assert_eq!(load(&client.store, "l").await.revision, writes);
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn run_003_a_dead_runner_loses_its_executions_after_30_seconds() {
    let workflow = Begun::new("w").step("a", slowly).repeatable().build();
    let (client, log, running) = begin(&workflow).await;
    sleep(seconds(6)).await;
    running.dies().await;
    let since = Instant::now();
    let other = run(runner(&client.store, &log, &workflow));
    client.wait(&workflow, "e").await.unwrap();
    // The last sign of life was at most five seconds before the death.
    let waited = since.elapsed() - seconds(10);
    assert!(waited > seconds(25) && waited <= seconds(35), "{waited:?}");
    assert_eq!(said(&log), "begin, begin, end");
    other.ends().await;
}

/// A runner that can lose its connection.
pub(super) fn cut_off<S: Store>(store: &S, log: &Log, workflow: &Whole) -> (Arc<Fate>, Running) {
    let fate = Fate::calm();
    let fated = Crashing {
        store: store.clone(),
        fate: fate.clone(),
    };
    (fate, run(runner(&fated, log, workflow)))
}

#[tokio::test(start_paused = true)]
async fn run_004_without_a_sign_of_life_no_effect_begins() {
    let workflow = Begun::new("w").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let (fate, running) = cut_off(&client.store, &log, &workflow);
    sleep(seconds(1)).await;
    fate.is_cut_off.store(true, Ordering::SeqCst);
    sleep(seconds(10)).await;
    client.start(&workflow, "early", &1).await.unwrap();
    client.wait(&workflow, "early").await.unwrap();
    sleep(seconds(15)).await;
    client.start(&workflow, "late", &1).await.unwrap();
    sleep(seconds(600)).await;
    let late = load(&client.store, "late").await;
    assert_eq!((late.revision, late.head.phase), (1, Phase::Ready));
    fate.is_cut_off.store(false, Ordering::SeqCst);
    client.wait(&workflow, "late").await.unwrap();
    assert_eq!(said(&log), "add 1, add 1");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_005_an_answer_from_a_runner_that_was_taken_for_dead() {
    async fn long(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        say(&cx, format!("begin {}", cx.attempt()));
        sleep(seconds(60)).await;
        Ok(value + cx.attempt())
    }
    let once = Begun::new("once").step("a", long).build();
    let again = Begun::new("again").step("a", long).repeatable().build();
    for (workflow, effects, result) in [(once, "begin 1", 2), (again, "begin 1, begin 2", 3)] {
        let client = Client::new(MemoryStore::new());
        let log = Log::default();
        let (fate, first) = cut_off(&client.store, &log, &workflow);
        client.start(&workflow, "e", &1).await.unwrap();
        sleep(seconds(1)).await;
        fate.is_cut_off.store(true, Ordering::SeqCst);
        let second = run(runner(&client.store, &log, &workflow));
        sleep(seconds(40)).await;
        if result == 2 {
            let outcome = client.wait(&workflow, "e").await.unwrap();
            assert_eq!(outcome, held("a", "the runner was lost"));
            // The answer comes, and nobody has to decide any more.
            sleep(seconds(30)).await;
        }
        let outcome = client.wait(&workflow, "e").await.unwrap();
        assert_eq!(outcome, Outcome::Ended(End::Completed(result)));
        assert_eq!(said(&log), effects);
        let late = load(&client.store, "e").await.records;
        let late = late
            .iter()
            .any(|record| matches!(record, Record::Late { .. }));
        assert_eq!(late, result == 3);
        first.ends().await;
        second.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn run_006_the_end_of_a_process_is_not_a_cancellation() {
    let workflow = Begun::new("w").step("a", slowly).step("b", add).build();
    let (client, log, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    let since = Instant::now();
    running.ends().await;
    assert_eq!(
        (said(&log).as_str(), since.elapsed().as_secs()),
        ("begin, end", 9)
    );
    let given_back = load(&client.store, "e").await.head;
    assert_eq!((given_back.owner, given_back.phase), (None, Phase::Ready));
    assert_eq!(given_back.step.as_deref(), Some("b"));
    let since = Instant::now();
    let running = run(runner(&client.store, &log, &workflow));
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(3)));
    assert!(since.elapsed() < seconds(1), "{:?}", since.elapsed());
    running.ends().await;

    // A step that is cut off may have happened.
    client.start(&workflow, "f", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &workflow).grace(seconds(2)));
    sleep(seconds(1)).await;
    let since = Instant::now();
    running.ends().await;
    assert_eq!(since.elapsed().as_secs(), 2);
    let outcome = client.wait(&workflow, "f").await.unwrap();
    assert_eq!(outcome, held("a", "the process ended before the step did"));

    // One that listens has not.
    let listens = Begun::new("l").step("a", listen).build();
    let (client, log, running) = begin(&listens).await;
    sleep(seconds(1)).await;
    running.ends().await;
    assert_eq!(said(&log), "Shutdown");
    assert_eq!(load(&client.store, "e").await.head.phase, Phase::Ready);
}

#[test]
fn run_006_the_grace_is_as_long_as_the_longest_effect() {
    let minutes = |count: u64| seconds(60 * count);
    let lane = Begun::new("lane")
        .step("x", add)
        .timeout(minutes(7))
        .build();
    let other = Begun::new("other").step("x", add).build();
    let instead = Begun::new("instead")
        .step("a", add)
        .repeatable()
        .timeout(minutes(60))
        .or_else("b", add)
        .timeout(minutes(6))
        .build();
    let undone = Begun::new("undone")
        .step("a", add)
        .repeatable()
        .timeout(minutes(8))
        .undo(take_back)
        .build();
    let repeats = Begun::new("repeats").step("a", add).repeatable().build();
    let grace = |flows: Flows<Log>| flows.longest_effect();
    assert_eq!(grace(Flows::new().with(repeats)), Duration::ZERO);
    let flows = Flows::new().with(instead);
    assert_eq!(grace(flows.clone()), minutes(6));
    let lanes = Begun::new("lanes")
        .all("l", (lane, other))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y));
    let flows = flows.with(lanes.build());
    assert_eq!(grace(flows.clone()), minutes(7));
    assert_eq!(grace(flows.with(undone)), minutes(8));
}

#[tokio::test(start_paused = true)]
async fn run_007_a_step_that_gives_no_answer() {
    async fn panics(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
        panic!("a secret")
    }
    async fn panics_when_dropped(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
        struct Bomb;
        impl Drop for Bomb {
            fn drop(&mut self) {
                panic!("a secret")
            }
        }
        let _bomb = Bomb;
        std::future::pending().await
    }
    async fn large(_: Cx<Log>, _: u32) -> Result<String, Failure> {
        Ok("x".repeat(1 << 20))
    }
    let flow = || Begun::new("w");
    let limit = seconds(3);
    let cases: [(Whole, &str); 4] = [
        (
            flow().step("a", slowly).timeout(limit).build(),
            "it ran out of time",
        ),
        (flow().step("a", panics).build(), "it panicked"),
        (
            flow().step("a", panics_when_dropped).timeout(limit).build(),
            "it panicked",
        ),
        (
            flow()
                .step("a", large)
                .step("b", async |_, _| Ok(1))
                .build(),
            "its result is too large for the journal",
        ),
    ];
    for (workflow, reason) in cases {
        let (client, _, running) = begin(&workflow).await;
        let outcome = client.wait(&workflow, "e").await.unwrap();
        assert_eq!(outcome, held("a", reason));
        running.ends().await;
    }
    // The largest there may be, with its quotes.
    let largest = async |_, _| Ok("x".repeat((1 << 20) - 2));
    let flow = flow().step("a", largest).step("b", async |_, _| Ok(1));
    let workflow = flow.build();
    let (client, _, running) = begin(&workflow).await;
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(1)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_008_a_step_learns_why_it_is_to_stop() {
    let workflow = Begun::new("w")
        .step("a", add)
        .undo(take_back)
        .step("b", listen)
        .build();
    let (client, log, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    client.pause("e").await.unwrap();
    let paused = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(
        (paused, said(&log).as_str()),
        (Outcome::Paused, "add 1, Pause")
    );
    client.resume("e").await.unwrap();
    sleep(seconds(1)).await;
    // The step answers a pause that is over by then: nobody holds that
    // against it.
    client.pause("e").await.unwrap();
    sleep(seconds(1) / 2).await;
    client.resume("e").await.unwrap();
    sleep(seconds(1)).await;
    let kim = client.by(Caller::new("kim"));
    kim.cancel("e").await.unwrap();
    let Outcome::Ended(End::Cancelled { by }) = client.wait(&workflow, "e").await.unwrap() else {
        panic!("it was cancelled")
    };
    assert_eq!(by.subject, "kim");
    assert_eq!(said(&log), "add 1, Pause, Pause, Cancel, take back 1");
    let revision = load(&client.store, "e").await.revision;
    client.cancel("e").await.unwrap();
    assert_eq!(load(&client.store, "e").await.revision, revision);
    running.ends().await;

    let refuses = Begun::new("no").step("x", async |_, _| {
        sleep(seconds(1)).await;
        Err::<u32, _>(Failure::refused("no"))
    });
    let listens = Begun::new("yes").step("x", listen);
    let lanes = Begun::new("lanes")
        .all("l", (refuses.build(), listens.build()))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y))
        .build();
    let (client, log, running) = begin(&lanes).await;
    let outcome = client.wait(&lanes, "e").await.unwrap();
    let Outcome::Ended(End::Failed { step, reason, .. }) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!((step.as_str(), reason.as_str()), ("l/no/x", "no"));
    assert_eq!(said(&log), "Refused");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_009_what_cannot_be_read_waits_and_stops_nothing_else() {
    // The same definition, but another build with another type.
    let workflow = Begun::new("w").step("a", add).build();
    let differs = Flow::<Log, String, _, _, _>::new("w")
        .step("a", async |_, _| Ok(7))
        .build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let flows = Flows::new().with(differs.clone());
    let log = Log::default();
    let running = run(Runner::new(&client, log.clone(), flows));
    let outcome = client.wait(&workflow, "e").await.unwrap();
    let unread = "this build cannot read a value the step needs";
    assert_eq!(outcome, held("a", unread));
    client.start(&differs, "f", &"x".into()).await.unwrap();
    client.wait(&differs, "f").await.unwrap();
    assert_eq!(load(&client.store, "e").await.records.len(), 1);
    running.ends().await;
    let running = run(runner(&client.store, &log, &workflow));
    sleep(seconds(65)).await;
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(2)));

    // A journal that something else wrote to.
    client.start(&workflow, "g", &1).await.unwrap();
    client.wait(&workflow, "g").await.unwrap();
    let loaded = load(&client.store, "g").await;
    let nonsense = Change {
        id: "g".into(),
        expect: loaded.revision,
        write: Uuid::new_v4(),
        records: vec![Record::Succeeded {
            step: "z".into(),
            value: crate::json::Json::null(),
        }],
        // It belonged to a runner that is gone.
        head: Head {
            phase: Phase::Ready,
            stands: false,
            wake_at: Some(Time::AT_ONCE),
            owner: Some(Uuid::new_v4()),
            ..loaded.head
        },
        calls: Call::Nobody,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: None,
    };
    client.store.append(None, &nonsense).await.unwrap();
    client.start(&workflow, "h", &1).await.unwrap();
    client.wait(&workflow, "h").await.unwrap();
    let head = load(&client.store, "g").await.head;
    assert_eq!((head.phase, head.stands), (Phase::Held, true));
    assert_eq!(head.owner, None);
    assert!(
        head.wake_at > Some(Time::AT_ONCE),
        "it is not read again at once"
    );
    let reason = head.reason.unwrap();
    assert!(
        reason.starts_with("the journal cannot be read: "),
        "{reason}"
    );
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_010_at_most_so_many_at_the_same_time() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let client = Client::new(MemoryStore::new());
    for id in ["a", "b", "c", "d", "e"] {
        client.start(&workflow, id, &1).await.unwrap();
    }
    let log = Log::default();
    let since = Instant::now();
    let running = run(runner(&client.store, &log, &workflow).concurrency(2));
    for id in ["a", "b", "c", "d", "e"] {
        client.wait(&workflow, id).await.unwrap();
    }
    assert_eq!(since.elapsed().as_secs(), 30);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_011_nobody_holds_what_only_waits_for_its_time() {
    let workflow = Begun::new("w")
        .step("a", async |cx: Cx<Log>, value| {
            say(&cx, format!("{} {}", cx.execution_id(), cx.attempt()));
            if cx.attempt() < 3 {
                return Err(Failure::temporary("later"));
            }
            Ok(value + 1)
        })
        .retry(Retry::attempts(3).doubling(seconds(101), seconds(1000)))
        .build();
    let (client, log, running) = begin(&workflow).await;
    let since = Instant::now();
    sleep(seconds(50)).await;
    let head = load(&client.store, "e").await.head;
    assert_eq!((head.owner, head.phase), (None, Phase::Waiting));
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(2)));
    let waited = since.elapsed();
    assert!(
        waited >= seconds(303) && waited < seconds(304),
        "{waited:?}"
    );
    assert_eq!(said(&log), "e 1, e 2, e 3");

    client.start(&workflow, "f", &1).await.unwrap();
    sleep(seconds(1)).await;
    let since = Instant::now();
    client.cancel("f").await.unwrap();
    client.wait(&workflow, "f").await.unwrap();
    assert!(since.elapsed() < seconds(1));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn pol_002_a_step_that_knows_when_it_may_try_again() {
    async fn busy(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        say(&cx, "busy");
        match cx.attempt() {
            1 => Err(Failure::later("busy", seconds(90))),
            2 => Err(Failure::temporary("busy")),
            3 => Ok(value),
            _ => Err(Failure::later("busy", seconds(90))),
        }
    }
    async fn undo(cx: Cx<Log>, _: u32, _: u32) -> Result<(), Failure> {
        busy(cx, 1).await.map(drop)
    }
    async fn always(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
        Err(Failure::later("full", seconds(90)))
    }
    let often = |count| Retry::attempts(count).every(seconds(10));
    let step = Begun::new("w").step("a", busy).retry(often(3)).build();
    let undone = Begun::new("w")
        .step("a", add)
        .retry(often(3))
        .undo(undo)
        .step("b", refuse)
        .build();
    let last = Begun::new("w").step("a", always).retry(often(2)).build();
    for (workflow, takes) in [(step, 100), (undone, 100), (last, 90)] {
        let (client, _, running) = begin(&workflow).await;
        let since = Instant::now();
        let outcome = client.wait(&workflow, "e").await.unwrap();
        assert!(matches!(outcome, Outcome::Ended(_)), "{outcome:?}");
        assert_eq!(since.elapsed().as_secs(), takes);
        running.ends().await;
    }
}

/// The store says when it is time. A runner whose clock is behind does not take the
/// execution and give it back until its own clock agrees, which would never end here.
#[tokio::test(start_paused = true)]
async fn run_011_a_runner_whose_clock_is_behind() {
    let workflow = Begun::new("w")
        .step("a", async |cx: Cx<Log>, value| match cx.attempt() {
            1 if value == 1 => Err(Failure::temporary("later")),
            1 => {
                sleep(Duration::from_millis(6500)).await;
                Ok(value)
            }
            _ => Ok(value),
        })
        .retry(Retry::attempts(2).every(seconds(7)))
        .build();
    let mut revisions = Vec::new();
    for lag in [0, 900] {
        let client = Client::new(MemoryStore::new());
        let (fate, running) = cut_off(&client.store, &Log::default(), &workflow);
        fate.lag.store(lag, Ordering::SeqCst);
        client.start(&workflow, "e", &1).await.unwrap();
        // The runner looks for more when this one ends: 6.1 seconds have to go by for the
        // store, and 7 for the runner.
        client.start(&workflow, "f", &2).await.unwrap();
        let ended = timeout(seconds(60), client.wait(&workflow, "e")).await;
        ended.expect("it goes on").unwrap();
        revisions.push(load(&client.store, "e").await.revision);
        running.ends().await;
    }
    assert_eq!(revisions[0], revisions[1]);
}

#[tokio::test(start_paused = true)]
async fn run_011_an_undo_waits_for_its_time_as_well() {
    let workflow = Begun::new("w")
        .step("a", add)
        .undo(async |cx: Cx<Log>, _, _| {
            say(&cx, format!("undo {}", cx.attempt()));
            match cx.attempt() {
                1 => Err(Failure::temporary("later")),
                _ => Ok(()),
            }
        })
        .retry(Retry::attempts(2).every(seconds(63)))
        .step("b", async |_, _| Err::<u32, _>(Failure::refused("no")))
        .build();
    let since = Instant::now();
    let (client, log, running) = begin(&workflow).await;
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert!(
        matches!(outcome, Outcome::Ended(End::Failed { .. })),
        "{outcome:?}"
    );
    assert_eq!(since.elapsed().as_secs(), 63);
    assert_eq!(said(&log), "add 1, undo 1, undo 2");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_008_an_undo_hears_a_pause_and_no_cancellation() {
    let workflow = Begun::new("w")
        .step("a", add)
        .undo(async |cx: Cx<Log>, _, _| {
            tokio::select! {
                stop = cx.stop_requested() => {
                    say(&cx, format!("undo: {stop:?}"));
                    Err(Failure::Interrupted)
                }
                () = sleep(seconds(10)) => {
                    say(&cx, "undone");
                    Ok(())
                }
            }
        })
        .step("b", listen)
        .build();
    let (client, log, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    client.cancel("e").await.unwrap();
    sleep(seconds(5)).await;
    client.pause("e").await.unwrap();
    assert_eq!(client.wait(&workflow, "e").await, Ok(Outcome::Paused));
    client.resume("e").await.unwrap();
    client.wait(&workflow, "e").await.unwrap();
    assert_eq!(said(&log), "add 1, Cancel, undo: Pause, undone");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_008_nobody_asked_it_to_stop() {
    let workflow = Begun::new("w")
        .step("a", async |cx: Cx<Log>, _| {
            say(&cx, cx.attempt().to_string());
            Err::<u32, _>(Failure::Interrupted)
        })
        .retry(Retry::attempts(3))
        .build();
    let (client, log, running) = begin(&workflow).await;
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert!(
        matches!(outcome, Outcome::Ended(End::Failed { .. })),
        "{outcome:?}"
    );
    assert_eq!(said(&log), "1, 2, 3");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn a_runner_does_not_read_what_it_wrote() {
    let workflow = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let fate = Fate::calm();
    let store = Crashing {
        store: client.store.clone(),
        fate: fate.clone(),
    };
    let running = run(runner(&store, &Log::default(), &workflow));
    client.wait(&workflow, "e").await.unwrap();
    assert_eq!(fate.loads.load(Ordering::SeqCst), 0);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_012_an_execution_that_its_runner_has_forgotten() {
    let workflow = Begun::new("w").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let (fate, running) = cut_off(&client.store, &log, &workflow);
    sleep(seconds(1)).await;
    let owner = *fate.runner.lock().unwrap();
    client.start(&workflow, "e", &1).await.unwrap();
    let loaded = load(&client.store, "e").await;
    let owned = Change {
        id: "e".into(),
        expect: 1,
        write: Uuid::new_v4(),
        records: Vec::new(),
        head: Head {
            owner,
            ..loaded.head
        },
        calls: Call::Nobody,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: None,
    };
    client.store.append(None, &owned).await.unwrap();
    let since = Instant::now();
    client.wait(&workflow, "e").await.unwrap();
    assert!(since.elapsed() <= seconds(5));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn stp_014_what_a_step_knows() {
    let workflow = Begun::new("w")
        .step("a", async |_: Cx<Log>, value| Ok(value + 1))
        .step("b", async |cx: Cx<Log>, value: u32| {
            let input: u32 = cx.input().map_err(|_| Failure::refused("no"))?;
            let wrong = cx.input::<String>().is_err();
            say(
                &cx,
                format!(
                    "{input} {wrong} {} {}",
                    cx.caller().subject,
                    cx.execution_id()
                ),
            );
            assert_eq!(cx.clone().idempotency_key(), cx.idempotency_key());
            assert_eq!(cx.idempotency_key().len(), 32);
            Ok(value)
        })
        .build();
    let log = Log::default();
    let client = Client::new(MemoryStore::new()).by(Caller::new("kim"));
    client.start(&workflow, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &workflow));
    let outcome = client.wait(&workflow, "e").await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(2))));
    assert_eq!(said(&log), "1 true kim e");
    running.ends().await;
    assert_ne!(Stop::Pause, Stop::Cancel);
}

#[tokio::test(start_paused = true)]
async fn a_store_that_does_not_answer_is_asked_less_and_less() {
    let workflow = Begun::new("w").build();
    let runner = runner(&MemoryStore::new(), &Log::default(), &workflow);
    let since = Instant::now();
    let asked = AtomicU32::new(0);
    let ask = || async {
        asked.fetch_add(1, Ordering::SeqCst);
        if since.elapsed() < seconds(60) {
            Err(StoreError::Unavailable)
        } else {
            Ok(())
        }
    };
    runner.shared.until_it_answers(ask).await;
    let asked = asked.into_inner();
    assert!((15..25).contains(&asked), "{asked}");
}

#[tokio::test(start_paused = true)]
async fn who_waits_does_not_read_with_every_write_of_others() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let (client, log, running) = begin(&workflow).await;
    let fate = Fate::calm();
    let counted = Client::new(Crashing {
        store: client.store.clone(),
        fate: fate.clone(),
    });
    let others = async {
        for number in 0..50 {
            sleep(Duration::from_millis(20)).await;
            let id = format!("o{number}");
            client.start(&workflow, &id, &1).await.unwrap();
            // One that is written more often than the one that is waited for.
            client.pause("o0").await.unwrap();
        }
    };
    let (outcome, ()) = tokio::join!(counted.wait(&workflow, "e"), others);
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(2))));
    let loads = fate.loads.load(Ordering::SeqCst);
    assert!(loads < 8, "{loads}");
    assert!(said(&log).starts_with("begin, begin"));
    running.ends().await;
}

#[cfg(feature = "postgres")]
#[test]
#[allow(clippy::unused_async)]
fn def_007_a_transaction_needs_a_database() {
    use crate::{Round, Tx};
    async fn step(_: Cx<Log>, _: Tx, value: u32) -> Result<u32, Failure> {
        Ok(value)
    }
    async fn round(
        _: Cx<Log>,
        _: Tx,
        value: u32,
        _: Option<u32>,
    ) -> Result<Round<u32, u32>, Failure> {
        Ok(Round::Done(value))
    }
    async fn undo(_: Cx<Log>, _: Tx, _: u32, _: u32) -> Result<(), Failure> {
        Ok(())
    }
    let new = || Begun::new("w");
    for workflow in [
        new().step_tx("a", step).build(),
        new().repeat_tx("a", round).build(),
        new().step("a", add).undo_tx(undo).build(),
    ] {
        let new = || runner(&MemoryStore::new(), &Log::default(), &workflow);
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(new));
        assert!(refused.is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn stp_010_steps_that_begin_together_have_their_own_keys() {
    fn keep(
        name: &'static str,
    ) -> impl Fn(Cx<Log>, u32) -> std::future::Ready<Result<u32, Failure>> {
        move |cx, value| {
            say(&cx, format!("{name} {}", cx.idempotency_key()));
            std::future::ready(Ok(value))
        }
    }
    let lane = |name: &'static str, step: &'static str| {
        let undo = move |cx: Cx<Log>, _: u32, _: u32| {
            say(&cx, format!("undo {step} {}", cx.idempotency_key()));
            std::future::ready(Ok(()))
        };
        Begun::new(name).step("s", keep(step)).undo(undo).build()
    };
    let workflow = Begun::new("w")
        .all("l", (lane("x", "l/x/s"), lane("y", "l/y/s")))
        .step("no", async |_, _: (u32, u32)| {
            Err::<u32, _>(Failure::refused("no"))
        })
        .build();
    let (client, log, running) = begin(&workflow).await;
    client.wait(&workflow, "e").await.unwrap();
    let mut written = Vec::new();
    for record in load(&client.store, "e").await.records {
        match record {
            Record::Began { step, key, .. } if step != "no" => {
                written.push(format!("{step} {key}"))
            }
            Record::UndoBegan { step, key, .. } => written.push(format!("undo {step} {key}")),
            _ => {}
        }
    }
    let mut seen = log.lock().unwrap().clone();
    written.sort();
    seen.sort();
    assert_eq!(written.len(), 4);
    assert_eq!(seen, written);
    let key = |line: &String| line.rsplit(' ').next().map(str::to_owned);
    let keys: std::collections::BTreeSet<_> = seen.iter().map(key).collect();
    assert_eq!(keys.len(), 4);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_005_a_late_answer_of_an_undo_is_not_the_one_of_the_next_attempt() {
    // The first attempt is refused when the second one has begun.
    let workflow = Begun::new("w")
        .step("a", add)
        .undo_repeatable(async |cx: Cx<Log>, _, _| {
            say(&cx, format!("undo {}", cx.attempt()));
            sleep(seconds(60)).await;
            match cx.attempt() {
                1 => Err(Failure::refused("no")),
                _ => Ok(()),
            }
        })
        .step("b", async |_, _| Err::<u32, _>(Failure::refused("no")))
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let (fate, first) = cut_off(&client.store, &log, &workflow);
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(1)).await;
    fate.is_cut_off.store(true, Ordering::SeqCst);
    let second = run(runner(&client.store, &log, &workflow));
    let outcome = client.wait(&workflow, "e").await;
    let failed = matches!(outcome, Ok(Outcome::Ended(End::Failed { .. })));
    assert!(failed, "{outcome:?}");
    assert_eq!(said(&log), "add 1, undo 1, undo 2");
    let late = |record: &Record| {
        matches!(
            record,
            Record::Late {
                attempt: 1,
                undo: true,
                ..
            }
        )
    };
    let records = load(&client.store, "e").await.records;
    assert!(records.iter().any(late), "{records:?}");
    first.ends().await;
    second.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_011_a_lane_keeps_its_time_beside_a_slow_one() {
    let slow = Begun::new("slow").step("s", async |_, value| {
        sleep(seconds(100)).await;
        Ok(value)
    });
    let again = Begun::new("again")
        .step("s", async |cx: Cx<Log>, value| match cx.attempt() {
            1 => Err(Failure::temporary("later")),
            _ => {
                sleep(seconds(63)).await;
                Ok(value)
            }
        })
        .retry(Retry::attempts(2).every(seconds(37)));
    let workflow = Begun::new("w")
        .all("l", (slow.build(), again.build()))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y))
        .build();
    let since = Instant::now();
    let (client, _, running) = begin(&workflow).await;
    let outcome = client.wait(&workflow, "e").await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(2))));
    assert_eq!(since.elapsed().as_secs(), 100);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_004_a_lane_goes_on_when_the_store_answers_again() {
    let lane = |name, first: u64, second: u64| {
        let takes = move |time: u64| {
            move |_: Cx<Log>, value: u32| async move {
                sleep(seconds(time)).await;
                Ok(value)
            }
        };
        let lane = Begun::new(name).step("a", takes(first));
        lane.step("b", takes(second)).build()
    };
    let workflow = Begun::new("w")
        .all("l", (lane("x", 100, 1), lane("y", 28, 60)))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y))
        .build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let since = Instant::now();
    let (fate, running) = cut_off(&client.store, &Log::default(), &workflow);
    sleep(seconds(1)).await;
    fate.is_cut_off.store(true, Ordering::SeqCst);
    sleep(seconds(28)).await;
    let begun = async || {
        let began = |record: &&Record| matches!(record, Record::Began { .. });
        let records = load(&client.store, "e").await.records;
        records.iter().filter(began).count()
    };
    assert_eq!(begun().await, 2, "y/b must not begin");
    fate.is_cut_off.store(false, Ordering::SeqCst);
    sleep(seconds(11)).await;
    assert_eq!(begun().await, 3);
    client.wait(&workflow, "e").await.unwrap();
    assert_eq!(since.elapsed().as_secs(), 101);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_006_what_was_to_be_tried_again_waits_for_the_next_runner() {
    static TRIES: AtomicU32 = AtomicU32::new(0);
    async fn later(_: Cx<Log>, value: u32) -> Result<u32, Failure> {
        match TRIES.fetch_add(1, Ordering::SeqCst) {
            0 => Err(Failure::temporary("later")),
            _ => Ok(value),
        }
    }
    let slow = Begun::new("slow").step("a", slowly);
    let again = Begun::new("again").step("b", later);
    let again = again.retry(Retry::attempts(3).every(seconds(2)));
    let workflow = Begun::new("w")
        .all("l", (slow.build(), again.build()))
        .step("sum", async |_, (x, y): (u32, u32)| Ok(x + y))
        .build();
    let (client, log, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    // Its time comes while the other lane is waited for.
    running.ends().await;
    assert_eq!(said(&log), "begin, end");
    assert_eq!(TRIES.load(Ordering::SeqCst), 1, "nothing more begins");
    let running = run(runner(&client.store, &log, &workflow));
    let outcome = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(outcome, Outcome::Ended(End::Completed(3)));
    running.ends().await;
}

/// A type whose own code panics when it is read for the next step.
#[tokio::test(start_paused = true)]
async fn run_009_a_panic_while_a_value_is_read() {
    #[derive(serde::Serialize)]
    struct Bomb(u32);
    impl<'de> serde::Deserialize<'de> for Bomb {
        fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            static READS: AtomicU32 = AtomicU32::new(0);
            let value = u32::deserialize(from)?;
            // The first time is right after the step.
            assert!(READS.fetch_add(1, Ordering::SeqCst) == 0, "secret");
            Ok(Self(value))
        }
    }
    let bomb = Begun::new("bomb")
        .step("a", async |_: Cx<Log>, value: u32| {
            Ok::<_, Failure>(Bomb(value))
        })
        .step("b", async |_: Cx<Log>, bomb: Bomb| Ok::<_, Failure>(bomb.0))
        .build();
    let slow = Begun::new("slow").step("s", slowly).build();
    let workflow = Begun::new("w").all("both", (bomb, slow)).build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let log = Log::default();
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, log.clone(), flows));
    sleep(seconds(30)).await;
    let head = load(&client.store, "e").await.head;
    let unread = "this build cannot read a value the step needs";
    assert_eq!(head.step.as_deref(), Some("both/bomb/b"));
    assert_eq!(head.reason.as_deref(), Some(unread));
    assert_eq!(said(&log), "begin, end");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_013_a_store_that_is_gone_for_a_while() {
    let workflow = Begun::new("w")
        .step("a", slowly)
        .sleep("s", seconds(5))
        .step("b", add)
        .build();
    for (from, long) in (0..20).flat_map(|from| [(from, 3), (from, 70)]) {
        let client = Client::new(MemoryStore::new());
        let log = Log::default();
        let (fate, running) = cut_off(&client.store, &log, &workflow);
        client.start(&workflow, "e", &1).await.unwrap();
        sleep(Duration::from_millis(1000 * from + 500)).await;
        fate.is_down.store(true, Ordering::SeqCst);
        sleep(seconds(1)).await;
        let before = said(&log);
        sleep(seconds(long)).await;
        // What is under way ends, and nothing begins.
        assert_eq!(said(&log).replace(", end", ""), before.replace(", end", ""));
        fate.is_down.store(false, Ordering::SeqCst);
        let outcome = client.wait(&workflow, "e").await.unwrap();
        assert_eq!(outcome, Outcome::Ended(End::Completed(3)), "{from} {long}");
        assert_eq!(said(&log), "begin, end, add 2");
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn run_009_a_journal_that_becomes_unreadable() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let (client, _, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    let loaded = load(&client.store, "e").await;
    let nonsense = Change {
        id: "e".into(),
        expect: loaded.revision,
        write: Uuid::new_v4(),
        records: vec![Record::Succeeded {
            step: "z".into(),
            value: crate::json::Json::null(),
        }],
        head: loaded.head,
        calls: Call::Nobody,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: None,
    };
    client.store.append(None, &nonsense).await.unwrap();
    sleep(seconds(30)).await;
    let head = load(&client.store, "e").await.head;
    assert_eq!(
        (head.phase, head.stands, head.owner),
        (Phase::Held, true, None)
    );
    client.start(&workflow, "f", &1).await.unwrap();
    client.wait(&workflow, "f").await.unwrap();
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_010_an_old_attempt_is_in_nobodys_way() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let (client, _, running) = begin(&workflow).await;
    sleep(seconds(1)).await;
    // It was given to another runner, and that one has given it back.
    let loaded = load(&client.store, "e").await;
    let free = Change {
        id: "e".into(),
        expect: loaded.revision,
        write: Uuid::new_v4(),
        records: Vec::new(),
        head: Head {
            phase: Phase::Ready,
            wake_at: Some(Time::AT_ONCE),
            owner: None,
            ..loaded.head
        },
        calls: Call::Runners,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: None,
    };
    client.store.append(None, &free).await.unwrap();
    client.start(&workflow, "f", &1).await.unwrap();
    sleep(seconds(1)).await;
    let records = load(&client.store, "f").await.records;
    assert!(matches!(records.last(), Some(Record::Began { .. })));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn run_012_a_store_that_writes_nothing_has_time_to_recover() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let since = Instant::now();
    let log = Log::default();
    let (fate, running) = cut_off(&client.store, &log, &workflow);
    sleep(seconds(1)).await;
    fate.unwritten.store(4, Ordering::SeqCst);
    client.wait(&workflow, "e").await.unwrap();
    // 0.2, 0.4, 0.8 and 1.6 seconds after the ten of the step.
    assert_eq!(since.elapsed(), seconds(13));
    assert_eq!(said(&log), "begin, end");
    running.ends().await;
}
