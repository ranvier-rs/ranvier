//! The rules of `docs/spec/changing.md` about the mode of a store.

use super::tests::{Begun, Log, Whole, add, load, refuse, run, runner, said, say, seconds, slowly};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Outcome, StartError};
use crate::flow::{Choice, Flow, node};
use crate::machine::record::Record;
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::operate::{ActError, Decision};
use crate::signal::{Answer, Signal};
use crate::step::{Cx, Failure};
use crate::store::MemoryStore;
use std::time::Duration;
use tokio::time::sleep;

const GO: Signal<u32> = Signal::new("go");

fn completed(value: u32) -> Outcome<u32> {
    Outcome::Ended(End::Completed(value))
}

fn stream(name: &'static str) -> crate::StreamWorkflow<Log, u32, u32, u32> {
    Flow::<Log, u32, u32, u32, node::Start>::new(name)
        .stream("items", |_, value: u32, _: crate::Items<u32>| async move {
            Ok::<u32, Failure>(value)
        })
        .build()
}

#[tokio::test(start_paused = true)]
async fn mod_001_a_store_that_takes_nothing_new() {
    let workflow = Begun::new("w").step("a", add).build();
    let items = stream("s");
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let flows = Flows::new()
        .with(workflow.clone())
        .with_stream(items.clone());
    let runner = Runner::new(&client, log.clone(), flows);
    let local = runner.local();
    let running = run(runner);
    assert_eq!(local.run(&workflow, "e", &1).await, Ok(completed(2)));

    for mode in [Mode::Draining, Mode::Stopped] {
        client.set_mode(mode, "a new version").await.unwrap();
        let refused = Err(StartError::NotAccepting);
        assert_eq!(client.start(&workflow, "f", &1).await, refused);
        let run = local.run(&workflow, "f", &1).await;
        assert_eq!(run, Err(StartError::NotAccepting));
        let open = local.open(&items, "g", &1).await;
        assert_eq!(open.err(), Some(StartError::NotAccepting));
        // What is there is answered as always.
        client.start(&workflow, "e", &1).await.unwrap();
        assert_eq!(local.run(&workflow, "e", &1).await, Ok(completed(2)));
        let differs = client.start(&workflow, "e", &2).await;
        assert_eq!(differs, Err(StartError::InputDiffers));
    }
    client.set_mode(Mode::Open, "it was nothing").await.unwrap();
    assert_eq!(local.run(&workflow, "f", &1).await, Ok(completed(2)));
    running.ends().await;
}

/// A step that starts another execution without waiting for it.
fn starts(client: &Client<MemoryStore>, other: &Whole) -> Whole {
    let (client, other) = (client.clone(), other.clone());
    Begun::new("starts")
        .step("a", slowly)
        .step("b", move |_, value| {
            let (client, other) = (client.clone(), other.clone());
            async move {
                let started = client.start(&other, "other", &value).await;
                started.map_err(|error| Failure::refused(error.to_string()))?;
                Ok(value)
            }
        })
        .build()
}

#[tokio::test(start_paused = true)]
async fn mod_002_what_is_there_goes_on_to_its_end() {
    async fn asked(
        _: Cx<Log>,
        (value, answer): (u32, Option<Answer<u32>>),
    ) -> Result<u32, Failure> {
        Ok(value + answer.map_or(0, |answer| answer.value))
    }
    async fn unsure(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
        say(&cx, "unsure");
        Err(Failure::unknown("?"))
    }
    let client = Client::new(MemoryStore::new());
    let child = Begun::new("child").step("a", add).build();
    let parent = Begun::new("parent")
        .step("a", slowly)
        .child("c", &child)
        .build();
    let waits = Begun::new("waits")
        .wait_for(&GO, seconds(600))
        .step("b", asked)
        .build();
    let holds = Begun::new("holds").step("a", unsure).build();
    let starts = starts(&client, &child);
    let all = [&child, &parent, &waits, &holds, &starts];
    for workflow in all {
        client
            .start(workflow, &workflow.plan.name, &1)
            .await
            .unwrap();
    }
    // Nobody has claimed one of them yet.
    client
        .set_mode(Mode::Draining, "a new version")
        .await
        .unwrap();
    let flows = all
        .into_iter()
        .fold(Flows::new(), |flows, workflow| flows.with(workflow.clone()));
    let running = run(Runner::new(&client, Log::default(), flows));
    assert_eq!(client.wait(&child, "child").await, Ok(completed(2)));
    assert_eq!(client.wait(&parent, "parent").await, Ok(completed(3)));
    assert_eq!(client.wait(&starts, "starts").await, Ok(completed(2)));
    assert_eq!(client.wait(&child, "other").await, Ok(completed(3)));
    client.signal("waits", &GO, &5).await.unwrap();
    assert_eq!(client.wait(&waits, "waits").await, Ok(completed(6)));
    let held = client.wait(&holds, "holds").await.unwrap();
    assert!(matches!(held, Outcome::Held(_)), "{held:?}");
    let happened = Decision::Happened(7.into());
    assert!(client.settle("holds", "a", happened).await.unwrap());
    assert_eq!(client.wait(&holds, "holds").await, Ok(completed(7)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn mod_004_nothing_begins_in_a_store_that_is_stopped() {
    let workflow = Begun::new("w")
        .step("a", slowly)
        .undo(super::tests::take_back)
        .step("b", refuse)
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&workflow, "e", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &workflow));
    sleep(seconds(1)).await;
    assert_eq!(said(&log), "begin");
    client
        .set_mode(Mode::Stopped, "a copy of last night")
        .await
        .unwrap();
    sleep(seconds(60)).await;
    // The answer is there, and the execution belongs to nobody.
    assert_eq!(said(&log), "begin, end");
    let loaded = load(&client.store, "e").await;
    assert_eq!((loaded.head.phase, loaded.head.owner), (Phase::Ready, None));
    let written = loaded.revision;
    // One that starts now does not begin anything either, and neither does an
    // undo.
    running.ends().await;
    let running = run(runner(&client.store, &log, &workflow));
    client.cancel("e").await.unwrap();
    sleep(seconds(60)).await;
    assert_eq!(load(&client.store, "e").await.revision, written + 1);
    assert_eq!(said(&log), "begin, end");
    client.set_mode(Mode::Open, "it is clean").await.unwrap();
    sleep(Duration::from_millis(100)).await;
    assert_eq!(said(&log), "begin, end, take back 1", "at once");
    running.ends().await;

    // Nor is a choice made.
    let arm = |name| Begun::new(name).step("s", add).build();
    let choice = Choice::when(|_: &u32| true, arm("one")).otherwise(arm("two"));
    let chooses = Begun::new("chooses").step("a", slowly).choose("c", choice);
    let chooses = chooses.build();
    client.start(&chooses, "f", &1).await.unwrap();
    let running = run(runner(&client.store, &log, &chooses));
    sleep(seconds(1)).await;
    client.set_mode(Mode::Stopped, "once more").await.unwrap();
    sleep(seconds(60)).await;
    let last = load(&client.store, "f").await.records.pop();
    assert!(matches!(last, Some(Record::Succeeded { .. })), "{last:?}");
    client.set_mode(Mode::Open, "it is clean").await.unwrap();
    assert_eq!(client.wait(&chooses, "f").await, Ok(completed(3)));
    running.ends().await;
}

#[tokio::test]
async fn mod_005_who_may_change_the_mode() {
    let client = Client::new(MemoryStore::new());
    let mode = client.mode().await.unwrap();
    assert_eq!(
        (mode.mode, mode.by, mode.reason, mode.at),
        Default::default()
    );
    let mut kim = Caller::new("kim");
    let set = async |caller: &Caller, reason: &str| {
        let client = client.by(caller.clone());
        client.set_mode(Mode::Draining, reason).await
    };
    assert!(matches!(
        set(&kim, " ").await,
        Err(ActError::NotApplicable(_))
    ));
    kim.tenant = Some("a".into());
    assert_eq!(set(&kim, "why").await, Err(ActError::Forbidden));
    kim.tenant = None;
    kim.agent = true;
    assert_eq!(set(&kim, "why").await, Err(ActError::Forbidden));
    assert_eq!(client.mode().await.unwrap().mode, Mode::Open);
    kim.agent = false;
    set(&kim, "why").await.unwrap();
    let mode = client.mode().await.unwrap();
    assert_eq!(mode.mode, Mode::Draining);
    assert_eq!(mode.by.unwrap().subject, "kim");
    assert_eq!(mode.reason.as_deref(), Some("why"));
    assert!(mode.at.is_some());
    kim.tenant = Some("a".into());
    let mode = client.by(kim).mode().await.unwrap();
    assert_eq!(
        (mode.mode, mode.by, mode.reason, mode.at),
        (Mode::Draining, None, None, None)
    );
}
