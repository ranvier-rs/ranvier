//! The rules of `docs/spec/waiting.md`, one after another.

use super::tests::{
    Begun, Log, Whole, add, held, listen, load, refuse, run, runner, said, say, seconds, slowly,
    take_back,
};
use super::{Flows, Runner};
use crate::caller::{Actor, Caller};
use crate::client::{Client, End, Outcome};
use crate::flow::{Choice, Refusal};
use crate::machine::plan::Retry;
use crate::machine::record::{self, Record, Time};
use crate::machine::view::Phase;
use crate::operate::Decision;
use crate::signal::{Answer, Signal, SignalError};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Call, Change, Head, MemoryStore, StoreError};
use std::collections::HashMap;
use std::time::Duration;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

const GO: Signal<u32> = Signal::new("go");
const MINUTE: Duration = Duration::from_secs(60);

async fn decide(cx: Cx<Log>, (value, answer): (u32, Option<Answer<u32>>)) -> Result<u32, Failure> {
    let text = match &answer {
        Some(answer) => format!("{} by {}", answer.value, answer.by.subject),
        None => "nobody".to_owned(),
    };
    say(&cx, text);
    Ok(value + answer.map_or(0, |answer| answer.value))
}

/// Adds one, and then what it is told to within a minute.
fn asks(name: &'static str) -> Whole {
    Begun::new(name)
        .step("a", add)
        .undo(take_back)
        .wait_for(&GO, MINUTE)
        .step("b", decide)
        .build()
}

fn completed(value: u32) -> Outcome<u32> {
    Outcome::Ended(End::Completed(value))
}

fn failed(outcome: Outcome<u32>) -> String {
    match outcome {
        Outcome::Ended(End::Failed { step, reason, .. }) => format!("{step}: {reason}"),
        other => panic!("{other:?}"),
    }
}

/// Without the time a runner takes to see something.
async fn a_moment() {
    sleep(Duration::from_millis(10)).await;
}

#[tokio::test(start_paused = true)]
async fn wai_001_the_first_answer_counts() {
    let workflow = asks("w");
    let client = Client::new(MemoryStore::new());
    let (kim, lee) = (client.by(Caller::new("kim")), client.by(Caller::new("lee")));
    client.start(&workflow, "e", &1).await.unwrap();
    client.start(&workflow, "f", &1).await.unwrap();
    // Before the execution comes there, and before anybody runs it.
    kim.signal("e", &GO, &5).await.unwrap();
    let written = load(&client.store, "e").await.revision;
    kim.signal("e", &GO, &5).await.unwrap();
    lee.signal("e", &GO, &5).await.unwrap();
    let other = lee.signal("e", &GO, &6).await;
    assert_eq!(other, Err(SignalError::AlreadyAnswered));
    assert_eq!(load(&client.store, "e").await.revision, written);

    let log = Log::default();
    let running = run(runner(&client.store, &log, &workflow));
    assert_eq!(client.wait(&workflow, "e").await, Ok(completed(7)));
    // While it waits. It is heard of at once.
    sleep(seconds(30)).await;
    let since = Instant::now();
    lee.signal("f", &GO, &2).await.unwrap();
    assert_eq!(client.wait(&workflow, "f").await, Ok(completed(4)));
    assert!(since.elapsed() < seconds(1));
    assert_eq!(said(&log), "add 1, add 1, 5 by kim, 2 by lee");
    // When it is long over, the answer is still the answer.
    kim.signal("e", &GO, &5).await.unwrap();
    let other = kim.signal("e", &GO, &6).await;
    assert_eq!(other, Err(SignalError::AlreadyAnswered));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_001_the_order_of_keys_is_no_other_answer() {
    type Map = HashMap<String, u32>;
    const MAP: Signal<Map> = Signal::new("map");
    async fn count(_: Cx<Log>, (_, map): (u32, Option<Answer<Map>>)) -> Result<u32, Failure> {
        Ok(map.map_or(0, |map| map.value.len() as u32))
    }
    let workflow = Begun::new("w")
        .wait_for(&MAP, MINUTE)
        .step("count", count)
        .build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let map = || (0..20).map(|key| (key.to_string(), key)).collect::<Map>();
    client.signal("e", &MAP, &map()).await.unwrap();
    client.signal("e", &MAP, &map()).await.unwrap();

    // What cannot be written, or is too large.
    const LONG: Signal<String> = Signal::new("map");
    let long = "x".repeat(client.store.value_limit());
    let long = client.signal("e", &LONG, &long).await;
    assert_eq!(long, Err(SignalError::TooLarge));
    const BAD: Signal<HashMap<Vec<u8>, u8>> = Signal::new("map");
    let bad = client.signal("e", &BAD, &[(vec![1], 1)].into()).await;
    assert_eq!(bad, Err(SignalError::BadValue));
}

#[tokio::test(start_paused = true)]
async fn wai_002_an_answer_that_comes_too_late() {
    let workflow = asks("w");
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&workflow, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &workflow));
    let since = Instant::now();
    a_moment().await;
    let waits = load(&client.store, "e").await.head;
    assert_eq!((waits.phase, waits.owner), (Phase::Waiting, None));
    assert_eq!(client.wait(&workflow, "e").await, Ok(completed(2)));
    let took = since.elapsed();
    assert!(took >= MINUTE && took < MINUTE + seconds(1), "{took:?}");
    let late = client.signal("e", &GO, &5).await;
    assert_eq!(late, Err(SignalError::TooLate));
    assert_eq!(said(&log), "add 1, nobody");

    // Nobody was there when the time was over: what is in the journal by the
    // time somebody is came first.
    client.start(&workflow, "f", &1).await.unwrap();
    a_moment().await;
    running.ends().await;
    sleep(2 * MINUTE).await;
    client.signal("f", &GO, &5).await.unwrap();
    let running = run(runner(&client.store, &log, &workflow));
    assert_eq!(client.wait(&workflow, "f").await, Ok(completed(7)));

    // It is to stop. That does not wait for the time.
    client.start(&workflow, "g", &1).await.unwrap();
    a_moment().await;
    client.cancel("g").await.unwrap();
    let late = client.signal("g", &GO, &5).await;
    assert_eq!(late, Err(SignalError::TooLate));
    let since = Instant::now();
    let end = client.wait(&workflow, "g").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Cancelled { .. })));
    assert!(since.elapsed() < seconds(1));
    assert!(said(&log).ends_with("add 1, take back 1"));

    const OTHER: Signal<u32> = Signal::new("other");
    let unknown = client.signal("g", &OTHER, &5).await;
    assert_eq!(unknown, Err(SignalError::NoSuchSignal));
    let missing = client.signal("x", &GO, &5).await;
    assert_eq!(missing, Err(SignalError::Store(StoreError::NotFound)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_002_a_way_that_was_not_chosen() {
    let choice = || {
        Choice::when(|value: &u32| *value > 10, asks("ask"))
            .when(|value| *value > 5, asks("ask-too"))
            .otherwise(Begun::new("as-is").build())
    };
    let workflow = Begun::new("w").choose("large", choice()).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&workflow, "e", &1).await.unwrap();
    client.start(&workflow, "f", &11).await.unwrap();
    // Nobody knows yet which one it will be.
    let which = client.signal("f", &GO, &5).await;
    assert_eq!(which, Err(SignalError::Ambiguous));
    let running = run(runner(&client.store, &log, &workflow));
    assert_eq!(client.wait(&workflow, "e").await, Ok(completed(1)));
    let within = client.signal_within("e", "large/ask", &GO, &5).await;
    assert_eq!(within, Err(SignalError::TooLate));
    a_moment().await;
    client.signal("f", &GO, &5).await.unwrap();
    assert_eq!(client.wait(&workflow, "f").await, Ok(completed(17)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_003_who_may_answer_what() {
    const BOSS: Signal<u32> = Signal::new("go")
        .allow(|caller, value| *value < 100 && caller.roles.iter().any(|role| role == "boss"));
    let workflow = Begun::new("w")
        .wait_for(&BOSS, MINUTE)
        .step("b", decide)
        .build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &1).await.unwrap();
    let mut boss = Caller::new("kim");
    boss.roles = vec!["boss".into()];
    let (kim, lee) = (client.by(boss), client.by(Caller::new("lee")));
    let forbidden = Err(SignalError::Forbidden);
    assert_eq!(lee.signal("e", &BOSS, &5).await, forbidden);
    assert_eq!(kim.signal("e", &BOSS, &100).await, forbidden);
    // A constant that says nothing about it.
    assert_eq!(kim.signal("e", &GO, &5).await, forbidden);
    assert_eq!(load(&client.store, "e").await.revision, 1);
    kim.signal("e", &BOSS, &5).await.unwrap();
    // Neither does it tell what was answered.
    assert_eq!(lee.signal("e", &BOSS, &5).await, forbidden);

    // Only those of the tenant know that it is there.
    let mut other = Caller::new("park");
    other.tenant = Some("other".into());
    let missing = client.by(other).signal("e", &BOSS, &5).await;
    assert_eq!(missing, Err(SignalError::Store(StoreError::NotFound)));
}

#[tokio::test(start_paused = true)]
async fn wai_004_the_same_signal_in_several_lanes() {
    async fn list(_: Cx<Log>, count: u32) -> Result<Vec<u32>, Failure> {
        Ok((0..count).collect())
    }
    async fn sum(_: Cx<Log>, values: Vec<u32>) -> Result<u32, Failure> {
        Ok(values.iter().sum())
    }
    let workflow = Begun::new("w")
        .step("list", list)
        .each("all", 1, asks("one"))
        .step("sum", sum)
        .build();
    let client = Client::new(MemoryStore::new());
    client.start(&workflow, "e", &3).await.unwrap();
    let within = async |lane: &str, value: u32| client.signal_within("e", lane, &GO, &value).await;
    // The list is not there yet, but whoever names an item means that one.
    assert_eq!(
        client.signal("e", &GO, &5).await,
        Err(SignalError::Ambiguous)
    );
    within("all/2", 30).await.unwrap();
    for wrong in ["all/02", "all/1000", "all/x", "all", "all/2/go", "x/2", ""] {
        let sent = within(wrong, 5).await;
        assert!(
            matches!(
                sent,
                Err(SignalError::NoSuchSignal | SignalError::Ambiguous)
            ),
            "{wrong}: {sent:?}"
        );
    }
    let log = Log::default();
    let running = run(runner(&client.store, &log, &workflow));
    a_moment().await;
    assert_eq!(
        client.signal("e", &GO, &5).await,
        Err(SignalError::Ambiguous)
    );
    assert_eq!(within("all/3", 5).await, Err(SignalError::NoSuchSignal));
    within("all/0", 10).await.unwrap();
    within("all/1", 20).await.unwrap();
    assert_eq!(
        client.wait(&workflow, "e").await,
        Ok(completed(1 + 2 + 3 + 60))
    );
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_005_a_time_that_was_written_down() {
    let workflow = Begun::new("w")
        .step("a", add)
        .sleep("wait", MINUTE)
        .step("b", add)
        .build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let begin = async |id| client.start(&workflow, id, &1).await.unwrap();
    begin("e").await;
    begin("f").await;
    let running = run(runner(&client.store, &log, &workflow));
    a_moment().await;
    let waits = load(&client.store, "e").await.head;
    assert_eq!((waits.phase, waits.owner), (Phase::Waiting, None));
    client.pause("f").await.unwrap();
    running.dies().await;
    sleep(seconds(30)).await;
    // The time goes on without a runner, and in another one.
    let since = Instant::now();
    let running = run(runner(&client.store, &log, &workflow));
    assert_eq!(client.wait(&workflow, "e").await, Ok(completed(3)));
    let took = since.elapsed();
    assert!(took > seconds(29) && took < seconds(31), "{took:?}");
    // And while it is paused.
    sleep(MINUTE).await;
    assert_eq!(client.wait(&workflow, "f").await, Ok(Outcome::Paused));
    let since = Instant::now();
    client.resume("f").await.unwrap();
    assert_eq!(client.wait(&workflow, "f").await, Ok(completed(3)));
    assert!(since.elapsed() < seconds(1));

    begin("g").await;
    a_moment().await;
    client.cancel("g").await.unwrap();
    let since = Instant::now();
    let end = client.wait(&workflow, "g").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Cancelled { .. })));
    assert!(since.elapsed() < seconds(1));
    running.ends().await;
}

/// A runner that has both.
fn both(
    client: &Client<MemoryStore>,
    log: &Log,
    parent: &Whole,
    child: &Whole,
) -> Runner<MemoryStore, Log> {
    let flows = Flows::new().with(parent.clone()).with(child.clone());
    Runner::new(client, log.clone(), flows)
}

async fn child_of(client: &Client<MemoryStore>, id: &str, step: &str) -> String {
    let awaited = client.explain(id).await.unwrap().awaited;
    let of = awaited.into_iter().find(|awaited| awaited.step == step);
    of.expect("it waits").execution.expect("for an execution")
}

#[tokio::test(start_paused = true)]
async fn wai_006_the_end_of_a_child() {
    async fn who(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        say(
            &cx,
            format!("{} for {}", cx.execution_id(), cx.caller().subject),
        );
        Ok(value * 10)
    }
    let child = Begun::new("c").step("who", who).build();
    let parent = Begun::new("w").step("a", add).child("c", &child).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let kim = client.by(Caller::new("kim"));
    kim.start(&parent, "e", &1).await.unwrap();
    // Any runner that has the other workflow runs it, and nobody else.
    let running = run(runner(&client.store, &log, &parent));
    a_moment().await;
    let id = child_of(&client, "e", "c").await;
    assert!(id.starts_with("~e~") && id.ends_with("-1"), "{id}");
    let waits = load(&client.store, "e").await.head;
    assert_eq!((waits.phase, waits.owner), (Phase::Waiting, None));
    assert_eq!(waits.wake_at, None);
    let other = run(runner(&client.store, &log, &child));
    assert_eq!(client.wait(&parent, "e").await, Ok(completed(20)));
    assert_eq!(client.wait(&child, &id).await, Ok(completed(20)));
    assert_eq!(said(&log), format!("add 1, {id} for kim"));
    running.ends().await;
    other.ends().await;

    // It failed, or was cancelled: it has undone what it did.
    let child = Begun::new("c")
        .step("a", add)
        .undo(take_back)
        .step("no", refuse)
        .build();
    let parent = Begun::new("w")
        .step("b", add)
        .undo(take_back)
        .child("c", &child)
        .build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let running = run(both(&client, &log, &parent, &child));
    client.start(&parent, "f", &1).await.unwrap();
    let end = client.wait(&parent, "f").await.unwrap();
    assert_eq!(failed(end), "c: no: no");
    assert_eq!(said(&log), "add 1, add 2, take back 2, take back 1");
    running.ends().await;

    let child = Begun::new("c").step("listen", listen).build();
    let parent = Begun::new("w").child("c", &child).build();
    let running = run(both(&client, &log, &parent, &child));
    client.start(&parent, "g", &1).await.unwrap();
    a_moment().await;
    let id = child_of(&client, "g", "c").await;
    let kim = client.by(Caller::new("kim"));
    kim.cancel(&id).await.unwrap();
    let end = client.wait(&parent, "g").await.unwrap();
    assert_eq!(failed(end), "c: it was cancelled by kim");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_006_a_child_that_was_closed() {
    let child = Begun::new("c").step("a", add).build();
    let parent = Begun::new("w").child("c", &child).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &parent));
    a_moment().await;
    let id = child_of(&client, "e", "c").await;
    let open = load(&client.store, &id).await;
    let closed = Change {
        id: id.clone(),
        expect: open.revision,
        write: Uuid::new_v4(),
        records: vec![Record::Ended(record::End::Closed {
            by: Actor {
                subject: "kim".into(),
                via: None,
                agent: false,
            },
            reason: "gone".into(),
            approved_by: None,
        })],
        head: Head {
            phase: Phase::Closed,
            stands: true,
            wake_at: None,
            owner: None,
            ..open.head
        },
        calls: Call::Waiters,
        after: 0,
        seal: None,
        troubles: false,
        birth: None,
        beside: Vec::new(),
        wakes: Some("e".into()),
    };
    client.store.append(None, &closed).await.unwrap();
    // Nobody can say what is left of it.
    let end = client.wait(&parent, "e").await;
    let why = "it was closed as it was by kim: gone";
    assert_eq!(end, Ok(held("c", why)));
    let offers = client.explain("e").await.unwrap().offers;
    let again = offers.iter().find(|offer| offer.action == "run_again");
    assert!(again.unwrap().needs_approval);
    // That is another execution.
    client.settle("e", "c", Decision::RunAgain).await.unwrap();
    a_moment().await;
    let other = child_of(&client, "e", "c").await;
    assert_eq!(other, id.replace("-1", "-2"));
    let both = run(runner(&client.store, &log, &child));
    assert_eq!(client.wait(&parent, "e").await, Ok(completed(2)));
    running.ends().await;
    both.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_007_a_child_and_its_parent_are_written_together() {
    let child = Begun::new("c").step("a", slowly).build();
    let parent = Begun::new("w").child("c", &child).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(both(&client, &log, &parent, &child));
    a_moment().await;
    let id = child_of(&client, "e", "c").await;
    // The start, and that it waits.
    assert_eq!(load(&client.store, "e").await.revision, 2);
    sleep(seconds(9)).await;
    assert_eq!(load(&client.store, "e").await.revision, 2);
    let since = Instant::now();
    assert_eq!(client.wait(&parent, "e").await, Ok(completed(2)));
    assert!(since.elapsed() < seconds(2));
    // The end of the child, and its own.
    let written = load(&client.store, "e").await;
    assert_eq!(written.revision, 4);
    assert_eq!(written.records.len(), 4);
    assert_eq!(load(&client.store, &id).await.revision, 3);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_008_a_cancellation_is_passed_on() {
    // It is asked, and its end is waited for.
    let child = Begun::new("c")
        .step("a", add)
        .undo(take_back)
        .step("b", listen)
        .build();
    let parent = Begun::new("w")
        .step("b", add)
        .undo(take_back)
        .child("c", &child)
        .build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(both(&client, &log, &parent, &child));
    a_moment().await;
    let id = child_of(&client, "e", "c").await;
    let kim = client.by(Caller::new("kim"));
    kim.cancel("e").await.unwrap();
    let is_by_kim =
        |outcome| matches!(outcome, Outcome::Ended(End::Cancelled { by }) if by.subject == "kim");
    assert!(is_by_kim(client.wait(&parent, "e").await.unwrap()));
    assert!(is_by_kim(client.wait(&child, &id).await.unwrap()));
    assert_eq!(said(&log), "add 1, add 2, Cancel, take back 2, take back 1");
    running.ends().await;

    // It succeeds all the same: then the parent undoes that.
    let child = Begun::new("c").step("a", slowly).build();
    let parent = Begun::new("w")
        .child("c", &child)
        .undo(take_back)
        .step("b", add)
        .build();
    let log = Log::default();
    let running = run(both(&client, &log, &parent, &child));
    client.start(&parent, "f", &1).await.unwrap();
    a_moment().await;
    kim.cancel("f").await.unwrap();
    assert!(is_by_kim(client.wait(&parent, "f").await.unwrap()));
    assert_eq!(said(&log), "begin, end, take back 1");
    running.ends().await;

    // Another lane is refused.
    let child = Begun::new("c").step("a", listen).build();
    async fn first(cx: Cx<Log>, value: (u32, u32)) -> Result<u32, Failure> {
        add(cx, value.0).await
    }
    let lanes = (
        Begun::new("x").child("c", &child).build(),
        Begun::new("y")
            .sleep("s", seconds(5))
            .step("no", refuse)
            .build(),
    );
    let parent = Begun::new("w").all("l", lanes).step("a", first).build();
    let log = Log::default();
    let running = run(both(&client, &log, &parent, &child));
    client.start(&parent, "g", &1).await.unwrap();
    a_moment().await;
    let id = child_of(&client, "g", "l/x/c").await;
    let end = client.wait(&parent, "g").await.unwrap();
    assert_eq!(failed(end), "l/y/no: no");
    let Outcome::Ended(End::Cancelled { by }) = client.wait(&child, &id).await.unwrap() else {
        panic!("it was cancelled")
    };
    assert_eq!(by.subject, "ranvier:parent");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn wai_008_to_pause_one_does_not_pause_the_other() {
    let child = Begun::new("c").step("a", slowly).build();
    let parent = Begun::new("w").child("c", &child).step("b", add).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(both(&client, &log, &parent, &child));
    a_moment().await;
    let id = child_of(&client, "e", "c").await;
    client.pause("e").await.unwrap();
    assert_eq!(client.wait(&child, &id).await, Ok(completed(2)));
    a_moment().await;
    // The result is written, and nothing begins.
    let written = load(&client.store, "e").await;
    let last = written.records.last().unwrap();
    assert!(matches!(last, Record::Succeeded { step, .. } if step == "c"));
    assert_eq!(said(&log), "begin, end");
    client.resume("e").await.unwrap();
    assert_eq!(client.wait(&parent, "e").await, Ok(completed(3)));
    running.ends().await;
}

/// Lanes for the list `0..count`, `at_once` at the same time.
async fn numbers(_: Cx<Log>, count: u32) -> Result<Vec<u32>, Failure> {
    Ok((0..count).collect())
}

async fn sum(_: Cx<Log>, values: Vec<u32>) -> Result<u32, Failure> {
    Ok(values.iter().sum())
}

#[tokio::test(start_paused = true)]
async fn lan_006_so_many_lanes_at_once() {
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let play = async |workflow: &Whole, id: &str, child: &Whole| {
        let running = run(both(&client, &log, workflow, child));
        client.start(workflow, id, &7).await.unwrap();
        let since = Instant::now();
        let outcome = client.wait(workflow, id).await.unwrap();
        let took = since.elapsed().as_secs();
        running.ends().await;
        (outcome, took)
    };
    let child = Begun::new("c").step("a", slowly).build();
    let of = |at_once, lane: Whole| {
        Begun::new("w")
            .step("list", numbers)
            .each("all", at_once, lane)
            .step("sum", sum)
            .build()
    };
    let effects = |at_once| of(at_once, Begun::new("one").step("a", slowly).build());
    let done = completed(28);
    assert_eq!(play(&effects(3), "e", &child).await, (done.clone(), 30));
    assert_eq!(play(&effects(7), "f", &child).await, (done.clone(), 10));
    assert_eq!(play(&effects(1), "g", &child).await, (done.clone(), 70));
    // Executions of their own count as well, although nobody drives this one.
    let children = of(3, Begun::new("one").child("c", &child).build());
    assert_eq!(play(&children, "h", &child).await, (done, 30));

    // What waits is in nobody's way.
    let sleeps = Begun::new("one").sleep("s", seconds(10)).build();
    assert_eq!(play(&of(1, sleeps), "i", &child).await, (completed(21), 10));

    // Undos.
    async fn slowly_back(_: Cx<Log>, _: u32, _: u32) -> Result<(), Failure> {
        sleep(seconds(10)).await;
        Ok(())
    }
    let undone = Begun::new("w")
        .step("list", numbers)
        .each(
            "all",
            3,
            Begun::new("one").step("a", add).undo(slowly_back).build(),
        )
        .step("sum", sum)
        .step("no", refuse)
        .build();
    let (outcome, took) = play(&undone, "j", &child).await;
    assert_eq!((failed(outcome), took), ("no: no".to_owned(), 30));
}

#[tokio::test(start_paused = true)]
async fn lan_006_lanes_in_lanes() {
    async fn twice(_: Cx<Log>, value: u32) -> Result<Vec<u32>, Failure> {
        Ok(vec![value; 4])
    }
    let play = async |outer, inner| {
        let lane = Begun::new("one")
            .step("twice", twice)
            .each("in", inner, Begun::new("a").step("a", slowly).build())
            .step("sum", sum)
            .build();
        let workflow = Begun::new("w")
            .step("list", numbers)
            .each("all", outer, lane)
            .step("sum", sum)
            .build();
        let (client, log) = (Client::new(MemoryStore::new()), Log::default());
        let running = run(runner(&client.store, &log, &workflow));
        client.start(&workflow, "e", &3).await.unwrap();
        let since = Instant::now();
        let outcome = client.wait(&workflow, "e").await.unwrap();
        assert_eq!(outcome, completed(4 * (1 + 2 + 3)));
        running.ends().await;
        since.elapsed().as_secs()
    };
    // Twelve effects of ten seconds.
    assert_eq!(play(12, 4).await, 10);
    assert_eq!(play(12, 2).await, 20);
    assert_eq!(play(4, 4).await, 30);
}

#[tokio::test(start_paused = true)]
async fn lan_006_whoever_waits_for_a_person_is_in_nobodys_way() {
    async fn odd(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        match value {
            0 => Err(Failure::unknown("who knows")),
            _ => add(cx, value).await,
        }
    }
    let lane = Begun::new("one").step("a", odd).build();
    let workflow = Begun::new("w")
        .step("list", numbers)
        .each("all", 1, lane)
        .step("sum", sum)
        .build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let running = run(runner(&client.store, &log, &workflow));
    client.start(&workflow, "e", &3).await.unwrap();
    let outcome = client.wait(&workflow, "e").await;
    assert_eq!(outcome, Ok(held("all/0/a", "who knows")));
    assert_eq!(said(&log), "add 1, add 2");
    let what = Decision::Happened(1.into());
    client.settle("e", "all/0/a", what).await.unwrap();
    assert_eq!(client.wait(&workflow, "e").await, Ok(completed(6)));
    running.ends().await;
}

/// More children than one write starts.
#[tokio::test(start_paused = true)]
async fn wai_007_many_children() {
    let child = Begun::new("c").step("a", add).build();
    let lane = Begun::new("one").child("c", &child).build();
    let workflow = Begun::new("w")
        .step("list", numbers)
        .each("all", 1000, lane)
        .step("sum", sum)
        .build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&workflow, "e", &250).await.unwrap();
    client.start(&workflow, "f", &250).await.unwrap();
    let running = run(both(&client, &log, &workflow, &child));
    let expected = completed((1..=250).sum());
    assert_eq!(client.wait(&workflow, "e").await, Ok(expected.clone()));
    assert_eq!(client.wait(&workflow, "f").await, Ok(expected));
    running.ends().await;

    // All of them are cancelled.
    let running = run(runner(&client.store, &log, &workflow));
    client.start(&workflow, "g", &250).await.unwrap();
    a_moment().await;
    let awaited = client.explain("g").await.unwrap().awaited;
    assert_eq!(awaited.len(), 250, "nobody waits for the next hundred");
    client.cancel("g").await.unwrap();
    a_moment().await;
    assert_eq!(load(&client.store, "g").await.head.phase, Phase::Waiting);
    let other = run(runner(&client.store, &log, &child));
    let end = client.wait(&workflow, "g").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Cancelled { .. })));
    running.ends().await;
    other.ends().await;
}

/// The refusal of an optional lane with a child is that of the child.
#[tokio::test(start_paused = true)]
async fn lan_002_an_optional_lane_with_a_child() {
    async fn reason(_: Cx<Log>, lanes: (Result<u32, Refusal>, u32)) -> Result<String, Failure> {
        Ok(lanes.0.unwrap_err().reason)
    }
    let child = Begun::new("c").step("no", refuse).build();
    let lanes = (
        Begun::new("x").child("c", &child).build().optional(),
        Begun::new("y").build(),
    );
    let workflow = Begun::new("w").all("l", lanes).step("why", reason).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let flows = Flows::new().with(workflow.clone()).with(child);
    let running = run(Runner::new(&client, log, flows));
    client.start(&workflow, "e", &1).await.unwrap();
    let outcome = client.wait(&workflow, "e").await;
    assert_eq!(outcome, Ok(Outcome::Ended(End::Completed("no: no".into()))));
    running.ends().await;
}

/// What a runner finds at the same moment: the other execution was refused, and
/// it is time to try a step in another lane again.
#[tokio::test(start_paused = true)]
async fn lan_003_nothing_begins_beside_a_refusal() {
    async fn busy(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
        say(&cx, "busy");
        Err(Failure::temporary("busy"))
    }
    async fn first(_: Cx<Log>, lanes: (u32, u32)) -> Result<u32, Failure> {
        Ok(lanes.0)
    }
    let child = Begun::new("c").step("no", refuse).build();
    let retry = Retry::attempts(5).every(seconds(5));
    let lanes = (
        Begun::new("x").child("c", &child).build(),
        Begun::new("y").step("a", busy).retry(retry).build(),
    );
    let parent = Begun::new("w").all("l", lanes).step("b", first).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    client.start(&parent, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &parent));
    a_moment().await;
    running.ends().await;
    let other = run(runner(&client.store, &log, &child));
    sleep(seconds(10)).await;
    other.ends().await;
    assert_eq!(said(&log), "busy");
    let running = run(runner(&client.store, &log, &parent));
    let end = client.wait(&parent, "e").await.unwrap();
    assert_eq!(failed(end), "l/x/c: no: no");
    assert_eq!(said(&log), "busy");
    running.ends().await;
}

/// A choice that panics, or whose value this build cannot read.
#[tokio::test(start_paused = true)]
async fn run_009_a_choice_that_cannot_be_made() {
    let choice = Choice::when(
        |value: &u32| *value / (*value - 1) > 1,
        Begun::new("a").build(),
    )
    .otherwise(Begun::new("b").step("b", add).build());
    let workflow = Begun::new("w").choose("which", choice).build();
    let (client, log) = (Client::new(MemoryStore::new()), Log::default());
    let running = run(runner(&client.store, &log, &workflow));
    client.start(&workflow, "e", &1).await.unwrap();
    let outcome = client.wait(&workflow, "e").await;
    let reason = "this build cannot read a value the step needs";
    assert_eq!(outcome, Ok(held("which", reason)));
    let head = load(&client.store, "e").await.head;
    assert!(head.wake_at > Some(Time::AT_ONCE));
    client.start(&workflow, "f", &2).await.unwrap();
    assert_eq!(client.wait(&workflow, "f").await, Ok(completed(2)));
    running.ends().await;
}
