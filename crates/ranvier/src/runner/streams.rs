//! The rules of `docs/spec/stream.md`.

use super::{Flows, Local, Runner};
use crate::client::{Client, End, Held, Outcome, StartError};
use crate::flow::{Flow, StreamWorkflow, node};
use crate::machine::plan::Retry;
use crate::machine::record::{Cause, Record, Request, Then};
use crate::operate::{ActError, Decision};
use crate::step::{Cx, Failure, Stop};
use crate::store::backend::Backend;
use crate::store::{Call, Change, Head, Loaded, MemoryStore, Store};
use crate::stream::{Disconnected, Items, Running};
use crate::testing::{Crashing, Fate, Fault};
use futures_core::Stream;
use std::future::{pending, poll_fn};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use uuid::Uuid;

#[derive(Default)]
struct App {
    said: Arc<Mutex<Vec<String>>>,
    fate: Option<Arc<Fate>>,
}
type Begun = Flow<App, u32, u32, u32, node::Start>;
type Counts = StreamWorkflow<App, u32, u32, u32>;
type Log = Arc<Mutex<Vec<String>>>;

const MINUTE: Duration = Duration::from_secs(60);

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn say(cx: &Cx<App>, what: impl Into<String>) {
    cx.said.lock().unwrap().push(what.into());
}

fn said(log: &Log) -> String {
    log.lock().unwrap().join(", ")
}

async fn moment(cx: &Cx<App>) {
    if let Some(fate) = &cx.fate {
        fate.passes().await;
    }
}

async fn pay(cx: Cx<App>, value: u32) -> Result<u32, Failure> {
    moment(&cx).await;
    say(&cx, "pay");
    moment(&cx).await;
    Ok(value)
}

async fn pay_back(cx: Cx<App>, _: u32, _: u32) -> Result<(), Failure> {
    let kept = cx.mark::<u32>().map_err(|_| Failure::refused("mark"))?;
    say(
        &cx,
        match kept {
            None => "pay back".to_owned(),
            Some(kept) => format!("pay back but {kept}"),
        },
    );
    Ok(())
}

/// Hands out as many items as it is told to.
async fn count(cx: Cx<App>, value: u32, items: Items<u32>) -> Result<u32, Failure> {
    for item in 0..value {
        items.send(item).await?;
    }
    say(&cx, "counted");
    Ok(value * 10)
}

/// The same, and says after every item how far it has come.
async fn mark(cx: Cx<App>, value: u32, items: Items<u32, u32>) -> Result<u32, Failure> {
    for item in 0..value {
        moment(&cx).await;
        items.send(item).await?;
        items.mark(item + 1).await?;
    }
    Ok(value * 10)
}

/// Hands out one item, and then nothing any more.
async fn stall(cx: Cx<App>, _: u32, items: Items<u32>) -> Result<u32, Failure> {
    items.send(0).await?;
    let stop = cx.stop_requested().await;
    say(&cx, format!("{stop:?}"));
    Err(Failure::Interrupted)
}

fn paid() -> Flow<App, u32, u32, u32, node::Step> {
    Begun::new("w").step("pay", pay).undo(pay_back)
}

struct Process<S> {
    local: Local<S, App>,
    log: Log,
    stop: oneshot::Sender<()>,
    task: JoinHandle<crate::store::Result<()>>,
}

impl<S: Store> Process<S> {
    async fn new(store: &S, workflow: &Counts) -> Self {
        Self::with(store, workflow, Log::default(), None).await
    }

    async fn with(store: &S, workflow: &Counts, log: Log, fate: Option<Arc<Fate>>) -> Self {
        let app = App {
            said: log.clone(),
            fate,
        };
        let flows = Flows::new().with_stream(workflow.clone());
        let runner = Runner::new(&Client::new(store.clone()), app, flows).grace(seconds(20));
        let local = runner.local();
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(runner.run(async { _ = stopped.await }));
        Self {
            local,
            log,
            stop,
            task,
        }
    }

    async fn ends(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn load(store: &impl Store, id: &str) -> Loaded {
    store.load(None, id).await.unwrap().unwrap()
}

async fn all<O>(stream: &mut Running<u32, O>) -> Vec<u32> {
    let mut all = Vec::new();
    while let Some(item) = stream.next().await {
        all.push(item);
    }
    all
}

fn failed(outcome: Outcome<u32>) -> (Cause, String) {
    match outcome {
        Outcome::Ended(End::Failed { cause, reason, .. }) => (cause, reason),
        other => panic!("{other:?}"),
    }
}

fn is_cancelled(outcome: &Outcome<u32>) -> bool {
    matches!(outcome, Outcome::Ended(End::Cancelled { by }) if by.subject == "ranvier:stream")
}

#[tokio::test(start_paused = true)]
async fn str_001_items_in_order_and_an_end_that_is_written() {
    /// It can be moved and nothing else.
    struct Item(std::cell::Cell<u32>);
    async fn give(_: Cx<App>, value: u32, items: Items<Item>) -> Result<u32, Failure> {
        for item in 0..value {
            items.send(Item(item.into())).await?;
        }
        Ok(value)
    }
    let store = MemoryStore::new();
    let workflow = paid().stream("give", give).build();
    let flows = Flows::new().with_stream(workflow.clone());
    let runner = Runner::new(&Client::new(store.clone()), App::default(), flows);
    let local = runner.local();
    let running = tokio::spawn(runner.run(pending()));
    sleep(seconds(1)).await;
    let mut stream = local.open(&workflow, "e", &200).await.unwrap();
    for expected in 0..200 {
        // For whoever takes any `Stream`, it is one.
        let next = if expected % 2 == 0 {
            stream.next().await
        } else {
            poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await
        };
        assert_eq!(next.unwrap().0.get(), expected);
    }
    assert!(stream.next().await.is_none());
    let written = load(&store, "e").await;
    assert!(matches!(written.records.last(), Some(Record::Ended(_))));
    assert_eq!(written.revision, 3, "one write for each step and the start");
    assert!(stream.next().await.is_none());
    let outcome = stream.outcome().await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(200))));
    // Whoever wants only the end does not have to take the items.
    let stream = local.open(&workflow, "f", &200).await.unwrap();
    let outcome = stream.outcome().await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(200))));
    running.abort();
}

#[tokio::test(start_paused = true)]
async fn str_002_a_stream_is_opened_once() {
    let store = MemoryStore::new();
    let workflow = paid().stream("count", count).build();
    let process = Process::new(&store, &workflow).await;
    let open = async |input| process.local.open(&workflow, "e", &input).await.map(drop);
    let mut first = process.local.open(&workflow, "e", &3).await.unwrap();
    assert_eq!(open(3).await, Err(StartError::AlreadyStarted));
    assert_eq!(open(4).await, Err(StartError::InputDiffers));
    assert_eq!(all(&mut first).await, [0, 1, 2]);
    assert_eq!(open(3).await, Err(StartError::AlreadyStarted));
    assert_eq!(said(&process.log), "pay, counted");
    let local = process.local.clone();
    process.ends().await;
    let late = local.open(&workflow, "f", &3).await.map(drop);
    assert_eq!(late, Err(StartError::NotRunning));
}

#[tokio::test(start_paused = true)]
async fn str_003_a_consumer_that_goes() {
    let store = MemoryStore::new();
    let client = Client::new(store.clone());
    let outcome = async |id: &str| {
        let outcome = client.wait_for::<u32>("w", id).await.unwrap();
        (is_cancelled(&outcome), outcome)
    };

    // While the step hands out items, and while it does something else.
    let endless = paid().stream("count", count).build();
    let process = Process::new(&store, &endless).await;
    let mut stream = process.local.open(&endless, "e", &1_000_000).await.unwrap();
    assert_eq!(stream.next().await, Some(0));
    drop(stream);
    assert!(outcome("e").await.0);
    assert_eq!(said(&process.log), "pay, pay back");
    let written = load(&store, "e").await.records;
    let last: Vec<_> = written.iter().rev().take(5).rev().collect();
    assert!(matches!(
        last[..],
        [
            Record::Requested { .. } | Record::Began { .. },
            ..,
            Record::Ended(_)
        ]
    ));
    process.ends().await;
    let stalls = paid().stream("stall", stall).build();
    let process = Process::new(&store, &stalls).await;
    let mut stream = process.local.open(&stalls, "f", &1).await.unwrap();
    assert_eq!(stream.next().await, Some(0));
    drop(stream);
    assert!(outcome("f").await.0);
    assert_eq!(said(&process.log), "pay, Cancel, pay back");
    process.ends().await;

    // It fails because of that, and has a result all the same.
    async fn stubborn(cx: Cx<App>, value: u32, items: Items<u32>) -> Result<u32, Failure> {
        while items.send(0).await == Ok(()) {}
        assert_eq!(items.send(0).await, Err(Disconnected));
        assert_eq!(cx.stop_requested().await, Stop::Cancel);
        if value == 1 {
            return Ok(7);
        }
        Err(Failure::refused("nobody listens"))
    }
    let stubborn = paid().stream("s", stubborn).build();
    let process = Process::new(&store, &stubborn).await;
    drop(process.local.open(&stubborn, "g", &1).await.unwrap());
    assert_eq!(outcome("g").await.1, Outcome::Ended(End::Completed(7)));
    assert_eq!(said(&process.log), "pay");
    drop(process.local.open(&stubborn, "h", &2).await.unwrap());
    assert!(outcome("h").await.0);

    // Somebody else cancels it.
    let mut stream = process.local.open(&stubborn, "i", &2).await.unwrap();
    stream.next().await.unwrap();
    client.cancel("i").await.unwrap();
    let Outcome::Ended(End::Cancelled { by }) = stream.outcome().await.unwrap() else {
        panic!("it was cancelled")
    };
    assert_eq!(by.subject, "ranvier:system");
    process.ends().await;
}

#[tokio::test(start_paused = true)]
async fn str_003_a_consumer_that_goes_before_the_stream() {
    async fn listen(cx: Cx<App>, _: u32) -> Result<u32, Failure> {
        let stop = cx.stop_requested().await;
        say(&cx, format!("{stop:?}"));
        Err(Failure::Interrupted)
    }
    async fn busy(_: Cx<App>, _: u32) -> Result<u32, Failure> {
        Err(Failure::temporary("busy"))
    }
    let store = MemoryStore::new();
    let long = Retry::attempts(9).every(60 * MINUTE);
    let listens = paid().step("b", listen).stream("count", count).build();
    let waits = paid()
        .step("b", busy)
        .retry(long)
        .stream("count", count)
        .build();
    for (id, workflow, expected) in [
        ("e", listens, "pay, Cancel, pay back"),
        ("f", waits, "pay, pay back"),
    ] {
        let process = Process::new(&store, &workflow).await;
        let stream = process.local.open(&workflow, id, &1).await.unwrap();
        sleep(seconds(10)).await;
        let since = Instant::now();
        drop(stream);
        let client = Client::new(store.clone());
        assert!(is_cancelled(&client.wait_for("w", id).await.unwrap()));
        assert_eq!(since.elapsed(), Duration::ZERO, "it does not wait");
        assert_eq!(said(&process.log), expected);
        process.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn str_004_the_end_of_the_process() {
    async fn slow(_: Cx<App>, value: u32, items: Items<u32>) -> Result<u32, Failure> {
        for item in 0..value {
            items.send(item).await?;
            sleep(seconds(1)).await;
        }
        Ok(value)
    }
    let store = MemoryStore::new();
    let client = Client::new(store.clone());
    // The grace is 20 seconds.
    let workflow = paid().stream("slow", slow).build();
    for (id, items, took) in [("e", 10, 10), ("f", 100, 20)] {
        let process = Process::new(&store, &workflow).await;
        let mut stream = process.local.open(&workflow, id, &items).await.unwrap();
        stream.next().await.unwrap();
        let (taken, ()) = tokio::join!(all(&mut stream), process.ends());
        assert_eq!(taken.len() + 1, took);
    }
    let log = Log::default();
    let next = Process::with(&store, &workflow, log.clone(), None).await;
    let outcome = client.wait_for::<u32>("w", "e").await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(10))));
    assert!(is_cancelled(&client.wait_for("w", "f").await.unwrap()));
    assert_eq!(said(&log), "pay back");
    next.ends().await;

    // A step before the stream ends in peace, and the stream does not begin.
    async fn late(cx: Cx<App>, value: u32) -> Result<u32, Failure> {
        sleep(seconds(5)).await;
        pay(cx, value).await
    }
    let workflow = Begun::new("w")
        .step("late", late)
        .undo(pay_back)
        .stream("slow", slow)
        .build();
    let process = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "g", &5).await.unwrap();
    let log = process.log.clone();
    let (taken, ()) = tokio::join!(all(&mut stream), process.ends());
    assert_eq!((taken.len(), said(&log).as_str()), (0, "pay"));
    let next = Process::with(&store, &workflow, log.clone(), None).await;
    assert!(is_cancelled(&stream.outcome().await.unwrap()));
    assert_eq!(said(&log), "pay, pay back");
    next.ends().await;
}

/// A lane that stops for another one that was refused does not cancel.
#[tokio::test(start_paused = true)]
async fn str_005_a_refusal_before_the_stream() {
    async fn no(_: Cx<App>, _: u32) -> Result<u32, Failure> {
        sleep(seconds(1)).await;
        Err(Failure::refused("no"))
    }
    async fn listen(cx: Cx<App>, _: u32) -> Result<u32, Failure> {
        let stop = cx.stop_requested().await;
        say(&cx, format!("{stop:?}"));
        Err(Failure::Interrupted)
    }
    let lane = |name| Begun::new(name);
    let lanes = (
        lane("x").step("no", no).build(),
        lane("y").step("listen", listen).build(),
    );
    async fn sum(_: Cx<App>, (x, y): (u32, u32)) -> Result<u32, Failure> {
        Ok(x + y)
    }
    let workflow = paid()
        .all("both", lanes)
        .step("sum", sum)
        .stream("count", count)
        .build();
    let process = Process::new(&MemoryStore::new(), &workflow).await;
    let mut stream = process.local.open(&workflow, "e", &1).await.unwrap();
    assert_eq!(stream.next().await, None);
    let outcome = stream.outcome().await.unwrap();
    assert_eq!(failed(outcome), (Cause::Refused, "no".to_owned()));
    assert_eq!(said(&process.log), "pay, Refused, pay back");
    process.ends().await;
}

/// Whatever happens to the process at any moment: what was paid is either
/// followed by the end of the stream or paid back, once.
#[tokio::test(start_paused = true)]
async fn str_004_a_fault_at_every_moment() {
    let workflow = paid().stream("mark", mark).build();
    let mut plays = 0;
    let faults = [
        Fault::DieBefore,
        Fault::DieAfter,
        Fault::NotWritten,
        Fault::NotConfirmed,
    ];
    for fault in faults {
        for at in 0.. {
            let store = MemoryStore::new();
            let log = Log::default();
            let fate = Fate::new(at, fault);
            let fated = Crashing {
                store: store.clone(),
                fate: fate.clone(),
            };
            let process = Process::with(&fated, &workflow, log.clone(), Some(fate.clone())).await;
            let took = Mutex::new(0);
            let consumer = async {
                let mut stream = process.local.open(&workflow, "e", &3).await?;
                while stream.next().await.is_some() {
                    *took.lock().unwrap() += 1;
                }
                Ok::<_, StartError>(())
            };
            let opened = tokio::select! {
                opened = consumer => opened,
                () = fate.dies() => Ok(()),
            };
            let took = *took.lock().unwrap();
            process.task.abort();
            _ = process.task.await;
            let next = Process::with(&store, &workflow, log.clone(), None).await;
            sleep(MINUTE).await;
            let name = format!("{fault:?} at {at}: {} and {took} items", said(&log));
            let Some(loaded) = store.load(None, "e").await.unwrap() else {
                assert!(took == 0 && said(&log).is_empty(), "{name}");
                next.ends().await;
                plays += 1;
                continue;
            };
            assert_eq!(opened, Ok(()), "{name}");
            // Nobody knows whether it was paid.
            let has_paid = said(&log).contains("pay");
            let client = Client::new(store.clone());
            let mut outcome = client.wait_for::<u32>("w", "e").await.unwrap();
            if matches!(outcome, Outcome::Held(_)) {
                let what = if has_paid {
                    Decision::Happened(3.into())
                } else {
                    Decision::DidNotHappen
                };
                assert!(client.settle("e", "pay", what).await.unwrap());
                outcome = client.wait_for("w", "e").await.unwrap();
            }
            let mark = loaded.head.positions.get("mark");
            let kept = mark.map_or(0, |mark| mark.value.read::<u32>().unwrap());
            assert!(kept <= took && took <= kept + 1, "{name}: kept {kept}");
            if outcome == Outcome::Ended(End::Completed(30)) {
                assert_eq!((took, said(&log).as_str()), (3, "pay"), "{name}");
            } else {
                assert!(is_cancelled(&outcome), "{name}: {outcome:?}");
                let expected = match (has_paid, kept) {
                    (false, _) => String::new(),
                    (true, 0) => "pay, pay back".to_owned(),
                    (true, kept) => format!("pay, pay back but {kept}"),
                };
                assert_eq!(said(&log), expected, "{name}");
            }
            next.ends().await;
            plays += 1;
            if !fate.is_past() {
                break;
            }
        }
    }
    assert!(plays > 40, "only {plays}");
}

#[tokio::test(start_paused = true)]
async fn str_005_waiting_before_the_stream() {
    async fn once_more(cx: Cx<App>, value: u32) -> Result<u32, Failure> {
        say(&cx, format!("try {}", cx.attempt()));
        match cx.attempt() {
            1 => Err(Failure::temporary("busy")),
            _ => Ok(value),
        }
    }
    let store = MemoryStore::new();
    let retry = Retry::attempts(2).every(60 * MINUTE);
    let workflow = Begun::new("w")
        .step("b", once_more)
        .retry(retry)
        .stream("count", count)
        .build();
    let process = Process::new(&store, &workflow).await;
    let other = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "e", &2).await.unwrap();
    sleep(30 * MINUTE).await;
    let owner = load(&store, "e").await.head.owner;
    assert_eq!(owner, Some(process.local.shared.id));
    assert_eq!(all(&mut stream).await, [0, 1]);
    assert_eq!(said(&process.log), "try 1, try 2, counted");
    assert_eq!(load(&store, "e").await.head.owner, None);
    other.ends().await;
    process.ends().await;

    async fn who_knows(cx: Cx<App>, _: u32) -> Result<u32, Failure> {
        say(&cx, "who knows");
        Err(Failure::unknown("a time limit"))
    }
    let workflow = paid()
        .step("b", who_knows)
        .undo(pay_back)
        .stream("count", count)
        .build();
    let process = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "f", &2).await.unwrap();
    assert_eq!(stream.next().await, None);
    let held = Outcome::Held(vec![Held {
        step: "b".into(),
        reason: "a time limit".into(),
    }]);
    assert_eq!(stream.outcome().await, Ok(held));
    let written = load(&store, "f").await;
    assert!(matches!(
        written.records.last(),
        Some(Record::Requested { .. })
    ));
    assert_eq!(written.head.owner, None);
    let client = Client::new(store.clone());
    let what = Decision::Happened(2.into());
    assert!(client.settle("f", "b", what).await.unwrap());
    assert!(is_cancelled(&client.wait_for("w", "f").await.unwrap()));
    assert_eq!(said(&process.log), "pay, who knows, pay back, pay back");
    process.ends().await;
}

#[tokio::test(start_paused = true)]
async fn str_006_the_time_limits() {
    /// Every item takes three seconds.
    async fn slow(_: Cx<App>, value: u32, items: Items<u32, u32>) -> Result<u32, Failure> {
        for item in 0..value {
            sleep(seconds(3)).await;
            items.send(item).await?;
            items.mark(item).await?;
        }
        Ok(0)
    }
    /// What it takes the consumer to take an item, and what comes of it.
    async fn play(workflow: &Counts, items: u32, takes: Duration) -> (Outcome<u32>, usize, u64) {
        let store = MemoryStore::new();
        let process = Process::new(&store, workflow).await;
        let since = Instant::now();
        let mut stream = process.local.open(workflow, "e", &items).await.unwrap();
        let mut count = 0;
        while stream.next().await.is_some() {
            count += 1;
            sleep(takes).await;
        }
        let took = since.elapsed().as_secs();
        let outcome = stream.outcome().await.unwrap();
        let is_undone = said(&process.log).contains("pay back");
        assert_eq!(
            is_undone,
            matches!(outcome, Outcome::Ended(End::Failed { .. }))
        );
        process.ends().await;
        (outcome, count, took)
    }
    let workflow = || paid().stream("slow", slow).buffer(1);
    let quick = Duration::ZERO;
    let done = Outcome::Ended(End::Completed(0));
    let timeout = || (Cause::Timeout, "it ran out of time".to_owned());
    let idle = || (Cause::Idle, "its next item took too long".to_owned());

    let (outcome, count, took) = play(&workflow().timeout(seconds(11)).build(), 9, quick).await;
    assert_eq!((failed(outcome), count, took), (timeout(), 3, 11));
    // The item is ready at the moment the limit is over.
    let (outcome, count, _) = play(&workflow().timeout(seconds(9)).build(), 9, quick).await;
    assert_eq!((failed(outcome), count), (timeout(), 2));
    // The limit that comes first is the cause, and the whole if both do.
    for longer in [2, 20] {
        let both = workflow().timeout(seconds(2)).idle(seconds(longer)).build();
        let (outcome, count, took) = play(&both, 9, quick).await;
        assert_eq!((failed(outcome), count, took), (timeout(), 0, 2));
    }
    let (outcome, count, took) = play(&workflow().idle(seconds(3)).build(), 9, quick).await;
    assert_eq!((failed(outcome), count, took), (idle(), 0, 3));
    assert_eq!(
        play(&workflow().idle(seconds(4)).build(), 9, quick).await.0,
        done
    );
    // Whoever does not take the items does not make the step idle, but uses up
    // the time of the whole.
    let slowly = seconds(20);
    let (outcome, count, _) = play(&workflow().idle(seconds(4)).build(), 5, slowly).await;
    assert_eq!((outcome, count), (done, 5));
    let both = workflow().idle(seconds(4)).timeout(MINUTE).build();
    let (outcome, count, _) = play(&both, 9, slowly).await;
    assert_eq!((failed(outcome), count), (timeout(), 4));

    /// The time to the next item goes on after a wait for a position.
    async fn marks(_: Cx<App>, _: u32, items: Items<u32, u32>) -> Result<u32, Failure> {
        items.send(1).await?;
        sleep(seconds(3)).await;
        items.mark(1).await?;
        sleep(seconds(3)).await;
        items.send(2).await?;
        Ok(0)
    }
    let marks = paid().stream("marks", marks).idle(seconds(5)).build();
    let process = Process::new(&MemoryStore::new(), &marks).await;
    let since = Instant::now();
    let mut stream = process.local.open(&marks, "e", &1).await.unwrap();
    sleep(seconds(10)).await;
    assert_eq!(all(&mut stream).await, [1]);
    // 3 seconds, a wait of 7, and 2 more.
    assert_eq!(since.elapsed(), seconds(12));
    assert_eq!(failed(stream.outcome().await.unwrap()), idle());
    process.ends().await;
}

#[tokio::test(start_paused = true)]
async fn str_007_a_stream_is_not_tried_again() {
    async fn fail(cx: Cx<App>, how: u32, items: Items<u32>) -> Result<String, Failure> {
        say(&cx, "fail");
        items.send(0).await?;
        match how {
            0 => Err(Failure::refused("no")),
            1 => Err(Failure::temporary("busy")),
            2 => Err(Failure::unknown("who knows")),
            3 => panic!("a secret"),
            4 => Ok("x".repeat(100_000_000)),
            _ => Err(Failure::Interrupted),
        }
    }
    let store = MemoryStore::new();
    let workflow = paid().stream("fail", fail).build();
    let flows = Flows::new().with_stream(workflow.clone());
    let log = Log::default();
    let app = App {
        said: log.clone(),
        fate: None,
    };
    let runner = Runner::new(&Client::new(store), app, flows);
    let local = runner.local();
    let running = tokio::spawn(runner.run(pending()));
    sleep(seconds(1)).await;
    for (how, expected) in [
        (0, Some((Cause::Refused, "no"))),
        (1, Some((Cause::Refused, "busy"))),
        (2, Some((Cause::Fault, "who knows"))),
        (3, Some((Cause::Fault, "it panicked"))),
        (
            4,
            Some((Cause::Fault, "its result is too large for the journal")),
        ),
        (5, None),
    ] {
        log.lock().unwrap().clear();
        let stream = local.open(&workflow, &format!("e{how}"), &how).await;
        let outcome = stream.unwrap().outcome().await.unwrap();
        let found = match &outcome {
            Outcome::Ended(End::Failed { cause, reason, .. }) => Some((*cause, reason.as_str())),
            Outcome::Ended(End::Cancelled { .. }) => None,
            other => panic!("{other:?}"),
        };
        assert_eq!(found, expected);
        assert_eq!(said(&log), "pay, fail, pay back");
    }
    running.abort();
}

#[tokio::test(start_paused = true)]
async fn str_008_how_far_it_has_come() {
    let store = MemoryStore::new();
    let workflow = paid().stream("mark", mark).build();
    let process = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "e", &9).await.unwrap();
    let before = load(&store, "e").await.revision;
    for item in 0..3 {
        assert_eq!(stream.next().await, Some(item));
        sleep(seconds(1)).await;
        let written = load(&store, "e").await;
        assert_eq!(written.revision, before + 1 + u64::from(item));
    }
    drop(stream);
    let client = Client::new(store.clone());
    assert!(is_cancelled(&client.wait_for("w", "e").await.unwrap()));
    assert_eq!(said(&process.log), "pay, pay back but 3");
    process.ends().await;

    /// It says how far it came when it learns that nobody listens any more.
    async fn at_the_end(cx: Cx<App>, _: u32, items: Items<u32, u32>) -> Result<u32, Failure> {
        for item in 0..3 {
            items.send(item).await?;
        }
        cx.stop_requested().await;
        items.mark(3).await?;
        say(&cx, "written");
        items.send(4).await?;
        Ok(0)
    }
    let workflow = paid().stream("s", at_the_end).build();
    let process = Process::new(&store, &workflow).await;
    for (id, takes, expected) in [
        ("f", 3, "pay, written, pay back but 3"),
        ("g", 2, "pay, pay back"),
    ] {
        process.log.lock().unwrap().clear();
        let mut stream = process.local.open(&workflow, id, &1).await.unwrap();
        for _ in 0..takes {
            stream.next().await.unwrap();
        }
        drop(stream);
        assert!(is_cancelled(&client.wait_for("w", id).await.unwrap()));
        assert_eq!(said(&process.log), expected);
    }

    // Another runner has cancelled it meanwhile, and this one does not know yet.
    process.log.lock().unwrap().clear();
    let mut stream = process.local.open(&workflow, "taken", &1).await.unwrap();
    for _ in 0..3 {
        stream.next().await.unwrap();
    }
    let written = load(&store, "taken").await;
    let by = crate::caller::Actor::library("stream");
    let taken_over = Change {
        id: "taken".into(),
        expect: written.revision,
        write: Uuid::new_v4(),
        records: vec![
            Record::Lost {
                step: "s".into(),
                runner: "this one".into(),
                then: Then::Hold,
            },
            Record::Requested {
                what: Request::Cancel,
                by,
            },
        ],
        head: Head {
            owner: Some(Uuid::new_v4()),
            ..written.head
        },
        calls: Call::Runners,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: None,
    };
    store.append(None, &taken_over).await.unwrap();
    assert!(is_cancelled(&stream.outcome().await.unwrap()));
    assert_eq!(said(&process.log), "pay, pay back");
    process.ends().await;

    /// What it says later does not matter.
    async fn bad(_: Cx<App>, length: u32, items: Items<u32, String>) -> Result<u32, Failure> {
        let position = "x".repeat(usize::try_from(length).unwrap());
        _ = items.mark(position).await;
        assert_eq!(items.send(1).await, Err(Disconnected));
        Ok(0)
    }
    let workflow = paid().stream("s", bad).build();
    let process = Process::new(&store, &workflow).await;
    let stream = process.local.open(&workflow, "h", &100_000_000).await;
    let expected = (
        Cause::Fault,
        "a position is too large for the journal".to_owned(),
    );
    assert_eq!(failed(stream.unwrap().outcome().await.unwrap()), expected);
    process.ends().await;
}

#[tokio::test(start_paused = true)]
async fn str_009_the_buffer() {
    async fn tell(cx: Cx<App>, value: u32, items: Items<u32>) -> Result<u32, Failure> {
        for item in 0..value {
            items.send(item).await?;
            cx.said.lock().unwrap().push(String::new());
        }
        Ok(0)
    }
    let store = MemoryStore::new();
    let workflow = || paid().stream("tell", tell);
    for (id, workflow, room) in [
        ("e", workflow().build(), 64),
        ("f", workflow().buffer(2).build(), 2),
    ] {
        let process = Process::new(&store, &workflow).await;
        let mut stream = process.local.open(&workflow, id, &100).await.unwrap();
        sleep(seconds(1)).await;
        // "pay" was said, too.
        let sent = || process.log.lock().unwrap().len() - 1;
        assert_eq!(sent(), room);
        stream.next().await.unwrap();
        sleep(seconds(1)).await;
        assert_eq!(sent(), room + 1);
        assert_eq!(all(&mut stream).await.len(), 99);
        process.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn str_010_a_step_that_keeps_the_way_for_its_items() {
    async fn leak(_: Cx<App>, _: u32, items: Items<u32>) -> Result<u32, Failure> {
        items.send(1).await?;
        tokio::spawn(async move {
            sleep(60 * MINUTE).await;
            drop(items);
        });
        Ok(0)
    }
    let store = MemoryStore::new();
    let workflow = paid().stream("leak", leak).build();
    let process = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "e", &1).await.unwrap();
    let taken = timeout(seconds(1), all(&mut stream)).await;
    assert_eq!(taken, Ok(vec![1]));
    process.ends().await;
}

/// Says how much was taken, a second later.
async fn settle(cx: Cx<App>, value: u32) -> Result<u32, Failure> {
    moment(&cx).await;
    sleep(seconds(1)).await;
    let kept = cx.mark::<u32>().map_err(|_| Failure::refused("mark"))?;
    say(&cx, format!("settle {}", kept.unwrap_or(0)));
    moment(&cx).await;
    Ok(value + 1)
}

#[tokio::test(start_paused = true)]
async fn str_011_what_comes_after_the_stream() {
    let store = MemoryStore::new();
    let client = Client::new(store.clone());
    let workflow = paid()
        .stream("mark", mark)
        .step("settle", settle)
        .step("more", pay)
        .build();
    let process = Process::new(&store, &workflow).await;
    let open = async |id| process.local.open(&workflow, id, &2).await.unwrap();

    // The consumer does not wait for it, and it does not need the consumer.
    let mut stream = open("e").await;
    let since = Instant::now();
    assert_eq!(all(&mut stream).await, [0, 1]);
    assert!(since.elapsed() < seconds(1));
    drop(stream);
    let done = Ok(Outcome::Ended(End::Completed(21)));
    assert_eq!(client.wait_for("w", "e").await, done);
    assert_eq!(said(&process.log), "pay, settle 2, pay");
    // Whoever stays learns the end of the whole.
    let mut stream = open("f").await;
    all(&mut stream).await;
    assert_eq!(stream.outcome().await, done);
    assert!(since.elapsed() >= seconds(2));

    // A pause has a meaning now.
    let mut stream = open("g").await;
    let paused = client.pause("g").await;
    assert!(matches!(paused, Err(ActError::NotApplicable(_))));
    all(&mut stream).await;
    client.pause("g").await.unwrap();
    let paused = client.wait_for::<u32>("w", "g").await;
    assert_eq!(paused, Ok(Outcome::Paused));
    client.resume("g").await.unwrap();
    assert_eq!(client.wait_for("w", "g").await, done);

    // The process ends, and another one goes on.
    let mut stream = open("h").await;
    all(&mut stream).await;
    let log = process.log.clone();
    process.task.abort();
    _ = process.task.await;
    log.lock().unwrap().clear();
    let next = Process::with(&store, &workflow, log.clone(), None).await;
    let held = client.wait_for::<u32>("w", "h").await.unwrap();
    assert!(matches!(held, Outcome::Held(_)), "{held:?}");
    let again = Decision::RunAgain;
    client.settle("h", "settle", again).await.unwrap();
    assert_eq!(client.wait_for("w", "h").await, done);
    assert_eq!(said(&log), "settle 2, pay");
    next.ends().await;
}

#[tokio::test(start_paused = true)]
async fn str_011_a_refusal_after_the_stream() {
    async fn no(_: Cx<App>, _: u32) -> Result<u32, Failure> {
        Err(Failure::refused("no"))
    }
    let store = MemoryStore::new();
    let workflow = paid().stream("mark", mark).step("no", no).build();
    let process = Process::new(&store, &workflow).await;
    let mut stream = process.local.open(&workflow, "e", &2).await.unwrap();
    assert_eq!(all(&mut stream).await, [0, 1]);
    let outcome = stream.outcome().await.unwrap();
    assert_eq!(failed(outcome), (Cause::Refused, "no".to_owned()));
    assert_eq!(said(&process.log), "pay, pay back but 2");
    process.ends().await;
}

/// Whatever happens to the process at any moment: what was handed out is either
/// settled or paid back, and never both.
#[tokio::test(start_paused = true)]
async fn str_011_a_fault_at_every_moment() {
    let after = || paid().stream("mark", mark).step("settle", settle);
    let workflow = after().repeatable().build();
    let (mut settled, mut undone) = (0, 0);
    for fault in [
        Fault::DieBefore,
        Fault::DieAfter,
        Fault::NotWritten,
        Fault::NotConfirmed,
    ] {
        for at in 0.. {
            let store = MemoryStore::new();
            let log = Log::default();
            let fate = Fate::new(at, fault);
            let fated = Crashing {
                store: store.clone(),
                fate: fate.clone(),
            };
            let process = Process::with(&fated, &workflow, log.clone(), Some(fate.clone())).await;
            let consumer = async {
                if let Ok(mut stream) = process.local.open(&workflow, "e", &3).await {
                    all(&mut stream).await;
                    _ = stream.outcome().await;
                }
            };
            tokio::select! {
                () = consumer => {}
                () = fate.dies() => {}
            }
            process.task.abort();
            _ = process.task.await;
            let next = Process::with(&store, &workflow, log.clone(), None).await;
            sleep(MINUTE).await;
            let said = said(&log);
            let name = format!("{fault:?} at {at}: {said}");
            if store.load(None, "e").await.unwrap().is_some() {
                let client = Client::new(store.clone());
                let mut outcome = client.wait_for::<u32>("w", "e").await.unwrap();
                if matches!(outcome, Outcome::Held(_)) {
                    let what = match said.is_empty() {
                        true => Decision::DidNotHappen,
                        false => Decision::Happened(3.into()),
                    };
                    client.settle("e", "pay", what).await.unwrap();
                    outcome = client.wait_for("w", "e").await.unwrap();
                }
                let said = self::said(&log);
                if is_cancelled(&outcome) {
                    assert!(!said.contains("settle"), "{name}");
                    assert_eq!(said.contains("pay"), said.contains("pay back"), "{name}");
                    undone += 1;
                } else {
                    let done = Outcome::Ended(End::Completed(31));
                    assert_eq!(outcome, done, "{name}");
                    assert!(said.starts_with("pay, settle 3"), "{name}");
                    assert!(!said.contains("back"), "{name}");
                    settled += 1;
                }
            }
            next.ends().await;
            if !fate.is_past() {
                break;
            }
        }
    }
    assert!(settled > 5 && undone > 5, "{settled} and {undone}");
}
