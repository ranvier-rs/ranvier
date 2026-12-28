//! The rules of `docs/spec/runner.md`, one after another.

use super::deaths::{Fate, Fated};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Held, Outcome, StartError};
use crate::flow::{Flow, Workflow, node};
use crate::machine::plan::Retry;
use crate::machine::record::{Record, Time};
use crate::machine::view::Phase;
use crate::step::{Cx, Failure, Stop};
use crate::store::backend::Backend;
use crate::store::{Change, Head, Loaded, MemoryStore, Store, StoreError};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

type Log = Arc<Mutex<Vec<String>>>;
type Begun = Flow<Log, u32, u32, u32, node::Start>;
type Whole = Workflow<Log, u32, u32>;

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn say(cx: &Cx<Log>, what: impl Into<String>) {
    cx.lock().unwrap().push(what.into());
}

fn said(log: &Log) -> String {
    log.lock().unwrap().join(", ")
}

async fn add(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
    say(&cx, format!("add {value}"));
    Ok(value + 1)
}

async fn take_back(cx: Cx<Log>, value: u32, _: u32) -> Result<(), Failure> {
    say(&cx, format!("take back {value}"));
    Ok(())
}

/// Takes ten seconds and does not listen.
async fn slowly(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
    say(&cx, "begin");
    sleep(seconds(10)).await;
    say(&cx, "end");
    Ok(value + 1)
}

/// Stops a second after it is asked to.
async fn listen(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
    let stop = cx.stop_requested().await;
    say(&cx, format!("{stop:?}"));
    sleep(seconds(1)).await;
    Err(Failure::Interrupted)
}

struct Running {
    stop: oneshot::Sender<()>,
    task: JoinHandle<Result<(), StoreError>>,
}

impl Running {
    async fn ends(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }

    /// The process is killed.
    async fn dies(self) {
        self.task.abort();
        _ = self.task.await;
    }
}

fn run<S: Store>(runner: Runner<S, Log>) -> Running {
    let (stop, stopped) = oneshot::channel();
    let task = tokio::spawn(runner.run(async { _ = stopped.await }));
    Running { stop, task }
}

/// A runner for one workflow.
fn runner<S: Store>(store: &S, log: &Log, workflow: &Whole) -> Runner<S, Log> {
    let flows = Flows::new().with(workflow.clone());
    Runner::new(&Client::new(store.clone()), log.clone(), flows)
}

async fn load<S: Store>(store: &S, id: &str) -> Loaded {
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

fn held(step: &str, reason: &str) -> Outcome<u32> {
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
    client.start(&workflow, "e", &1).await.unwrap();
    client.start(&workflow, "e", &1).await.unwrap();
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
    let not_there = Err(StoreError::NotFound);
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
    let too_early = local.run(&workflow, "e", &1).await;
    assert_eq!(too_early, Err(StartError::NotRunning));
    let running = run(runner);
    sleep(seconds(1)).await;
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
    let gone = tokio::time::timeout(seconds(1), local.run(&workflow, "f", &1)).await;
    assert!(gone.is_err());
    let client = Client::new(store);
    assert_eq!(client.wait(&workflow, "f").await, Ok(ended));

    running.ends().await;
    let too_late = local.run(&workflow, "g", &1).await;
    assert_eq!(too_late, Err(StartError::NotRunning));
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
fn cut_off<S: Store>(store: &S, log: &Log, workflow: &Whole) -> (Arc<Fate>, Running) {
    let fate = Fate::calm();
    let fated = Fated {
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
        head: Head {
            phase: Phase::Ready,
            wake_at: Some(Time(i64::MIN)),
            ..loaded.head
        },
        birth: None,
    };
    client
        .store
        .append(None, &nonsense)
        .await
        .unwrap()
        .ok()
        .unwrap();
    client.start(&workflow, "h", &1).await.unwrap();
    client.wait(&workflow, "h").await.unwrap();
    let head = load(&client.store, "g").await.head;
    assert_eq!((head.phase, head.stands), (Phase::Held, true));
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
        .retry(Retry::attempts(3).doubling(seconds(100), seconds(1000)))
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
        waited >= seconds(300) && waited < seconds(301),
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
        birth: None,
    };
    client
        .store
        .append(None, &owned)
        .await
        .unwrap()
        .ok()
        .unwrap();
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
    client.wait(&workflow, "e").await.unwrap();
    assert_eq!(said(&log), "1 true kim e");
    running.ends().await;
    assert_ne!(Stop::Pause, Stop::Cancel);
}
