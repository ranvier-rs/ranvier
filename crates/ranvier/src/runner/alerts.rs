//! The rules of `docs/spec/trouble.md`. Those with a store are for any one.

use super::deaths::FAULTS;
use super::tests::{
    Begun, Log, Whole, add, cut_off, load, refuse, run, said, say, seconds, take_back,
};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Outcome};
use crate::flow::{Flow, Workflow, node};
use crate::machine::record::{Record, Started};
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::operate::Decision;
use crate::signal::Signal;
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{MemoryStore, Store, Troubled};
use crate::testing::{Crashing, Fate};
use crate::trouble::{Trouble, tell};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

type Tells = Workflow<Log, Trouble, ()>;

async fn send(cx: Cx<Log>, trouble: Trouble) -> Result<(), Failure> {
    let Trouble {
        execution,
        workflow,
        tenant,
        state,
        step,
        reason,
    } = trouble;
    let of = Option::unwrap_or_default;
    let (tenant, step, reason): (String, String, String) = (of(tenant), of(step), of(reason));
    assert_eq!(cx.caller().tenant.clone().unwrap_or_default(), tenant);
    say(
        &cx,
        format!("{workflow} {execution} {tenant} {state} {step}: {reason}"),
    );
    Ok(())
}

fn tells() -> Tells {
    Flow::<Log, Trouble, Trouble, Trouble, node::Start>::new("tell")
        .step("send", send)
        .repeatable()
        .build()
}

fn with(workflow: &Whole) -> Flows<Log> {
    Flows::new().with(workflow.clone()).on_trouble(tells())
}

async fn started<S: Store>(store: &S, id: &str) -> Started {
    match load(store, id).await.records.swap_remove(0) {
        Record::Started(started) => started,
        other => panic!("{other:?}"),
    }
}

/// The id of the execution that tells of this trouble.
async fn alert_of<S: Store>(store: &S, id: &str, number: u32) -> String {
    let key = started(store, id).await.key;
    let begins = if id.starts_with('~') { "" } else { "~" };
    format!("{begins}{id}~{}-trouble-{number}", &key[..8])
}

/// Until so much was said, and nothing more for a moment.
async fn hears(log: &Log, count: usize) -> String {
    for _ in 0..1000 {
        if log.lock().unwrap().len() >= count {
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    sleep(Duration::from_millis(300)).await;
    said(log)
}

async fn unknown(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
    Err(Failure::unknown("who knows"))
}

pub(crate) async fn a_failure_and_what_waits<S: Store>(store: &S) {
    let client = Client::new(store.clone());
    let fails = Begun::new("fails").step("a", add).step("b", refuse).build();
    let waits = Begun::new("waits").step("a", unknown).build();
    let log = Log::default();
    let flows = with(&fails).with(waits.clone());
    let running = run(Runner::new(&client, log.clone(), flows));
    let mut kim = Caller::new("kim");
    kim.tenant = Some("red".into());
    client.by(kim).start(&fails, "e", &1).await.unwrap();
    client.wait(&fails, "e").await.unwrap();
    assert_eq!(hears(&log, 2).await, "add 1, fails e red failed b: no");
    let alert = started(store, &alert_of(store, "e", 1).await).await;
    assert_eq!(alert.caller.subject, "ranvier:trouble");
    assert_eq!(alert.caller.tenant.as_deref(), Some("red"));

    log.lock().unwrap().clear();
    client.start(&waits, "f", &1).await.unwrap();
    client.wait(&waits, "f").await.unwrap();
    assert_eq!(hears(&log, 1).await, "waits f  held a: who knows");
    // It waits again, for the same reason.
    log.lock().unwrap().clear();
    let again = client.settle("f", "a", Decision::RunAgain).await;
    assert_eq!(again, Ok(true));
    assert_eq!(hears(&log, 1).await, "waits f  held a: who knows");
    // What does not end so is no trouble.
    log.lock().unwrap().clear();
    client.cancel("f").await.unwrap();
    // A runner has it at the moment, perhaps.
    let happened = || Decision::Happened(3.into());
    while client.settle("f", "a", happened()).await != Ok(true) {
        sleep(Duration::from_millis(20)).await;
    }
    client.wait(&waits, "f").await.unwrap();
    assert_eq!(hears(&log, 0).await, "");
    running.ends().await;

    // Nobody tells of it for a while: once for all of it then.
    let flows = Flows::new().with(waits.clone());
    let running = run(Runner::new(&client, log.clone(), flows));
    client.start(&waits, "g", &1).await.unwrap();
    client.wait(&waits, "g").await.unwrap();
    client.settle("g", "a", Decision::RunAgain).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    client.wait(&waits, "g").await.unwrap();
    running.ends().await;
    assert_eq!(said(&log), "");
    let running = run(Runner::new(&client, log.clone(), with(&waits)));
    assert_eq!(hears(&log, 1).await, "waits g  held a: who knows");
    let alert = alert_of(store, "g", 2).await;
    assert_eq!(load(store, &alert).await.workflow, "tell");
    running.ends().await;

    // A runner that has read this before the other one told of it.
    let id = "g".to_owned();
    tell(store, &tells().plan, Troubled { id, number: 1 })
        .await
        .unwrap();
    let alert = alert_of(store, "g", 1).await;
    assert!(store.load(None, &alert).await.unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn tro_001_somebody_is_told_once() {
    a_failure_and_what_waits(&MemoryStore::new()).await;
}

/// Lanes wait one after another.
#[tokio::test(start_paused = true)]
async fn tro_001_every_lane_that_begins_to_wait() {
    async fn later(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        sleep(seconds(10)).await;
        unknown(cx, value).await
    }
    async fn sum(_: Cx<Log>, (one, two): (u32, u32)) -> Result<u32, Failure> {
        Ok(one + two)
    }
    let lanes = (
        Begun::new("x").step("x", unknown).build(),
        Begun::new("y").step("y", later).build(),
    );
    let workflow = Begun::new("w").all("both", lanes).step("sum", sum).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let running = run(Runner::new(&client, log.clone(), with(&workflow)));
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(5)).await;
    let first = "w e  held both/x/x: who knows";
    assert_eq!(said(&log), first, "while the other lane goes on");
    sleep(seconds(60)).await;
    assert_eq!(said(&log), format!("{first}, {first}"));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn tro_002_whenever_a_runner_dies() {
    let workflow = Begun::new("w")
        .step("a", add)
        .repeatable()
        .undo_repeatable(take_back)
        .step("b", refuse)
        .repeatable()
        .build();
    let mut moments = 0;
    for fault in FAULTS {
        for at in 0.. {
            let (store, log) = (MemoryStore::new(), Log::default());
            let client = Client::new(store.clone());
            let fate = Fate::new(at, fault);
            let fated = Crashing {
                store: store.clone(),
                fate: fate.clone(),
            };
            let one = Runner::new(&Client::new(fated), log.clone(), with(&workflow));
            let one = run(one);
            sleep(seconds(1)).await;
            client.start(&workflow, "e", &1).await.unwrap();
            tokio::select! {
                () = fate.dies() => {}
                () = sleep(seconds(30)) => {}
            }
            one.dies().await;
            let two = run(Runner::new(&client, log.clone(), with(&workflow)));
            sleep(seconds(60)).await;
            two.ends().await;
            let why = format!("{fault:?} at {at}: {}", said(&log));
            let alert = alert_of(&store, "e", 1).await;
            let end = load(&store, &alert).await.head.phase;
            assert_eq!(end, Phase::Completed, "{why}");
            let next = alert_of(&store, "e", 2).await;
            assert!(store.load(None, &next).await.unwrap().is_none(), "{why}");
            assert!(store.troubled("tell", "").await.unwrap().is_empty());
            if !fate.is_past() {
                break;
            }
            moments += 1;
        }
    }
    assert!(moments > 20, "{moments}");
}

pub(crate) async fn what_was_before<S: Store>(store: &S) {
    let client = Client::new(store.clone());
    let workflow = Begun::new("w").step("a", refuse).build();
    let log = Log::default();
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, log.clone(), flows));
    client.start(&workflow, "old", &1).await.unwrap();
    client.wait(&workflow, "old").await.unwrap();
    running.ends().await;
    sleep(Duration::from_millis(20)).await;
    let running = run(Runner::new(&client, log.clone(), with(&workflow)));
    sleep(Duration::from_millis(500)).await;
    running.ends().await;
    // From now on it is known, also while it does not run.
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, log.clone(), flows));
    client.start(&workflow, "new", &1).await.unwrap();
    client.wait(&workflow, "new").await.unwrap();
    // That this is written to the old one is no trouble of it.
    client.restart(&workflow, "old", "again").await.unwrap();
    client.wait(&workflow, "again").await.unwrap();
    running.ends().await;
    let running = run(Runner::new(&client, log.clone(), with(&workflow)));
    hears(&log, 2).await;
    sleep(Duration::from_millis(500)).await;
    let mut told = log.lock().unwrap().clone();
    told.sort();
    assert_eq!(told, ["w again  failed a: no", "w new  failed a: no"]);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn tro_003_nobody_is_told_of_what_was_before() {
    what_was_before(&MemoryStore::new()).await;
}

#[tokio::test(start_paused = true)]
async fn tro_004_who_tells_of_trouble_is_in_trouble() {
    async fn cannot(cx: Cx<Log>, trouble: Trouble) -> Result<(), Failure> {
        say(&cx, format!("cannot tell of {}", trouble.execution));
        Err(Failure::refused("no line"))
    }
    let part = Flow::<Log, Trouble, Trouble, Trouble, node::Start>::new("part")
        .step("send", cannot)
        .build();
    let tell = Flow::<Log, Trouble, Trouble, Trouble, node::Start>::new("tell")
        .child("part", &part)
        .build();
    let workflow = Begun::new("w").step("a", refuse).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let flows = Flows::new()
        .with(workflow.clone())
        .with(part)
        .on_trouble(tell);
    let running = run(Runner::new(&client, log.clone(), flows));
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(600)).await;
    assert_eq!(said(&log), "cannot tell of e");
    let alert = load(&client.store, &alert_of(&client.store, "e", 1).await).await;
    assert_eq!(alert.head.phase, Phase::Failed);
    running.ends().await;
}

/// The row of the alert says so, and not its journal.
#[tokio::test(start_paused = true)]
async fn tro_004_who_tells_of_trouble_does_not_fit_any_more() {
    const GO: Signal<u32> = Signal::new("go");
    let tell = Flow::<Log, Trouble, Trouble, Trouble, node::Start>::new("tell")
        .wait_for(&GO, seconds(36000))
        .step("send", async |cx: Cx<Log>, (trouble, _)| {
            send(cx, trouble).await
        })
        .build();
    let workflow = Begun::new("w").step("a", refuse).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let flows = || Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, log.clone(), flows().on_trouble(tell)));
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(10)).await;
    running.ends().await;
    let alert = alert_of(&client.store, "e", 1).await;
    client.signal(&alert, &GO, &1).await.unwrap();
    let running = run(Runner::new(&client, log.clone(), with(&workflow)));
    sleep(seconds(600)).await;
    assert_eq!(load(&client.store, &alert).await.head.phase, Phase::Held);
    assert_eq!(said(&log), "");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn tro_005_a_store_that_takes_nothing_new() {
    async fn late(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
        sleep(seconds(10)).await;
        Err(Failure::refused("no"))
    }
    let workflow = Begun::new("w").step("a", late).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let running = run(Runner::new(&client, log.clone(), with(&workflow)));
    let set = async |mode| client.set_mode(mode, "why").await.unwrap();
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(5)).await;
    set(Mode::Draining).await;
    sleep(seconds(30)).await;
    assert_eq!(said(&log), "w e  failed a: no");
    set(Mode::Open).await;
    client.start(&workflow, "f", &1).await.unwrap();
    sleep(seconds(5)).await;
    set(Mode::Stopped).await;
    sleep(seconds(30)).await;
    // Nothing begins in one that is stopped, not even this.
    assert_eq!(load(&client.store, "f").await.head.phase, Phase::Failed);
    let alert = alert_of(&client.store, "f", 1).await;
    assert!(client.store.load(None, &alert).await.unwrap().is_none());
    client.set_mode(Mode::Open, "why").await.unwrap();
    sleep(seconds(6)).await;
    assert_eq!(said(&log), "w e  failed a: no, w f  failed a: no");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn tro_006_what_waits_for_long_is_told_once() {
    const GO: Signal<u32> = Signal::new("go");
    type Texts = Flow<Log, u32, u32, u32, node::Start>;
    async fn text(_: Cx<Log>, _: (String, Option<crate::Answer<u32>>)) -> Result<u32, Failure> {
        Ok(1)
    }
    async fn number(_: Cx<Log>, _: (u32, Option<crate::Answer<u32>>)) -> Result<u32, Failure> {
        Ok(1)
    }
    async fn as_text(_: Cx<Log>, _: u32) -> Result<String, Failure> {
        Ok("1".into())
    }
    let hour = seconds(3600);
    let before = Begun::new("w").step("a", add).wait_for(&GO, hour);
    let before = before.step("b", number).build();
    // The same steps with another type.
    let after = Texts::new("w").step("a", as_text).wait_for(&GO, hour);
    let after = after.step("b", text).build();
    // Another workflow without the step it has come to.
    let other = Begun::new("w").version("2").step("c", add).build();
    for (new, reason) in [
        (after, "cannot read a value"),
        (other, "there is no upgrade from its version"),
    ] {
        let client = Client::new(MemoryStore::new());
        let log = Log::default();
        let running = run(Runner::new(&client, log.clone(), with(&before)));
        client.start(&before, "e", &1).await.unwrap();
        sleep(seconds(1)).await;
        client.signal("e", &GO, &1).await.unwrap();
        running.dies().await;
        log.lock().unwrap().clear();
        let running = run(Runner::new(&client, log.clone(), with(&new)));
        sleep(seconds(1200)).await;
        let told = said(&log);
        assert_eq!(log.lock().unwrap().len(), 1, "{told}");
        assert!(told.contains(reason), "{told}");
        let head = load(&client.store, "e").await.head;
        assert_eq!(head.phase, Phase::Held);
        running.ends().await;
    }
}

/// An answer that comes after the end is written, and is no new trouble.
#[tokio::test(start_paused = true)]
async fn tro_001_a_late_answer_after_the_end() {
    let workflow = Begun::new("w")
        .step("a", async |cx: Cx<Log>, value: u32| {
            if cx.attempt() == 1 {
                sleep(seconds(60)).await;
                return Ok(value);
            }
            Err(Failure::refused("no"))
        })
        .repeatable()
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let (fate, first) = cut_off(&client.store, &log, &workflow);
    client.start(&workflow, "e", &1).await.unwrap();
    sleep(seconds(1)).await;
    fate.is_cut_off.store(true, Ordering::SeqCst);
    let second = run(Runner::new(&client, log.clone(), with(&workflow)));
    sleep(seconds(600)).await;
    let records = load(&client.store, "e").await.records;
    assert!(matches!(records.last(), Some(Record::Late { .. })));
    assert_eq!(said(&log), "w e  failed a: no");
    first.ends().await;
    second.ends().await;
}

#[tokio::test(start_paused = true)]
async fn an_execution_that_somebody_waits_for_in_vain() {
    // That of the child and that of the parent, which fails because of it.
    let child = Begun::new("c").step("a", refuse).build();
    let parent = Begun::new("w").child("c", &child).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let flows = with(&parent).with(child);
    let running = run(Runner::new(&client, log.clone(), flows));
    client.start(&parent, "e", &1).await.unwrap();
    let end = client.wait(&parent, "e").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Failed { .. })));
    let told = hears(&log, 2).await;
    assert_eq!(told.matches("failed").count(), 2, "{told}");
    assert!(told.contains("c ~e~") && told.contains("w e  failed c: "));
    running.ends().await;
}
