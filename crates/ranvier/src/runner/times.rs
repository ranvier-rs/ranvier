//! The rules of `docs/spec/schedule.md`. Those with a store are for any one.
#![cfg(feature = "schedule")]

use super::deaths::FAULTS;
use super::tests::{Begun, Log, Whole, add, load, run, said, say, seconds};
use super::{Flows, Runner};
use crate::caller::Caller;
use crate::client::Client;
use crate::cron::{Schedule, Tick};
use crate::machine::record::{Record, Started, Time};
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::operate::ActError;
use crate::schedule::{Advance, Missed, Overlap, Rule, Scheduled};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Beside, MemoryStore, Store, StoreError};
use crate::testing::{Crashing, Fate};
use std::time::Duration;
use tokio::time::sleep;

/// 2027-01-01T00:00:30Z.
const NOW: i64 = 1_798_761_630_000;
const MINUTE: u64 = 60;

fn store() -> MemoryStore {
    MemoryStore::new().at(NOW)
}

fn since(tick: &Tick) -> u32 {
    let since = tick.at.duration_since(std::time::UNIX_EPOCH).unwrap();
    u32::try_from(since.as_secs() / 60 - 1_798_761_600 / 60).unwrap()
}

/// Its input is the minute of the year.
fn flows(workflow: &Whole, schedule: Schedule) -> Flows<Log> {
    let flows = Flows::new().with(workflow.clone());
    flows.schedule(schedule, workflow, |tick| since(&tick))
}

fn every(minutes: u32) -> Schedule {
    Schedule::cron("s", &format!("*/{minutes} * * * *"), "UTC")
}

fn quick() -> Whole {
    Begun::new("w").step("a", add).build()
}

async fn long(cx: Cx<Log>, minute: u32) -> Result<u32, Failure> {
    say(&cx, format!("long {minute}"));
    sleep(seconds(150)).await;
    Ok(minute)
}

async fn only<S: Store>(client: &Client<S>) -> Scheduled {
    let mut all = client.schedules().await.unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn minute(schedule: &Scheduled) -> i64 {
    (schedule.next.unwrap() - 1_798_761_600_000) / 60_000
}

#[tokio::test(start_paused = true)]
async fn sch_001_every_time_is_one_execution() {
    let client = Client::new(store());
    let log = Log::default();
    // The time does not come together with a look at the store.
    sleep(seconds(3)).await;
    let one = run(Runner::new(
        &client,
        log.clone(),
        flows(&quick(), every(1).tenant("red")),
    ));
    let two = run(Runner::new(
        &client,
        log.clone(),
        flows(&quick(), every(1).tenant("red")),
    ));
    sleep(seconds(26)).await;
    assert_eq!(said(&log), "");
    sleep(seconds(2)).await;
    assert_eq!(said(&log), "add 1", "at the time, and not seconds later");
    sleep(seconds(2 * MINUTE)).await;
    assert_eq!(said(&log), "add 1, add 2, add 3");
    let id = "~s@2027-01-01T00:03:00Z";
    let loaded = load(&client.store, id).await;
    let Record::Started(Started { caller, .. }) = &loaded.records[0] else {
        panic!("{:?}", loaded.records);
    };
    assert_eq!(caller.subject, "ranvier:schedule:s");
    assert_eq!(caller.tenant.as_deref(), Some("red"));
    let schedule = only(&client).await;
    assert_eq!(schedule.last.as_deref(), Some(id));
    assert_eq!((minute(&schedule), schedule.skipped), (4, 0));
    assert!(schedule.has_runner && !schedule.is_running && !schedule.is_held);
    assert_eq!((&*schedule.cron, &*schedule.zone), ("*/1 * * * *", "UTC"));
    // Nobody may do as if they were this one.
    let mut caller = Caller::new("kim");
    caller.tenant = Some("blue".into());
    assert_eq!(client.by(caller.clone()).schedules().await.unwrap(), []);
    caller.tenant = Some("red".into());
    assert_eq!(client.by(caller).schedules().await.unwrap().len(), 1);
    one.ends().await;
    two.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sch_001_whenever_a_runner_dies() {
    let mut moments = 0;
    for fault in FAULTS {
        for at in 0.. {
            let (store, log) = (store(), Log::default());
            let client = Client::new(store.clone());
            let fate = Fate::new(at, fault);
            let fated = Crashing {
                store: store.clone(),
                fate: fate.clone(),
            };
            // A store without a scheduled time, as after the first start.
            let workflow = Begun::new("w").step("a", add).repeatable().build();
            let flows = || flows(&workflow, every(1));
            let one = run(Runner::new(&Client::new(fated), log.clone(), flows()));
            tokio::select! {
                () = fate.dies() => {}
                () = sleep(seconds(3 * MINUTE)) => {}
            }
            one.dies().await;
            let two = run(Runner::new(&client, log.clone(), flows()));
            sleep(seconds(5 * MINUTE + 20)).await;
            two.ends().await;
            let why = format!("{fault:?} at {at}: {}", said(&log));
            // Every time since the first one has its execution, and it is done.
            let last = only(&client).await;
            assert!(minute(&last) >= 6, "{why}");
            assert_eq!(last.skipped, 0, "{why}");
            for minute in 1..minute(&last) {
                let id = format!("~s@2027-01-01T00:0{minute}:00Z");
                let end = load(&store, &id).await.head.phase;
                assert_eq!(end, Phase::Completed, "{id}, {why}");
            }
            if !fate.is_past() {
                break;
            }
            moments += 1;
        }
    }
    assert!(moments > 20, "{moments}");
}

/// The clock of the store was set back: a time comes again.
#[tokio::test(start_paused = true)]
async fn sch_001_a_time_that_comes_twice() {
    let store = store();
    let client = Client::new(store.clone());
    let log = Log::default();
    let running = run(Runner::new(&client, log.clone(), flows(&quick(), every(1))));
    sleep(seconds(MINUTE + 40)).await;
    running.ends().await;
    assert_eq!(said(&log), "add 1, add 2");
    client.hold_schedule("s", "the clock").await.unwrap();
    client.release_schedule("s").await.unwrap();
    let again = Client::new(store.at(NOW));
    let running = run(Runner::new(&again, log.clone(), flows(&quick(), every(1))));
    sleep(seconds(40)).await;
    assert_eq!(minute(&only(&again).await), 2, "it has had the first one");
    sleep(seconds(2 * MINUTE)).await;
    assert_eq!(said(&log), "add 1, add 2, add 3");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sch_002_the_one_before_has_not_ended() {
    let workflow = Begun::new("w").step("a", long).build();
    for (schedule, effects, skipped) in [
        (every(1), "long 1, long 4", 3),
        (
            every(1).overlap(Overlap::Start),
            "long 1, long 2, long 3, long 4, long 5",
            0,
        ),
    ] {
        let client = Client::new(store());
        let log = Log::default();
        let running = run(Runner::new(
            &client,
            log.clone(),
            flows(&workflow, schedule),
        ));
        sleep(seconds(5 * MINUTE)).await;
        assert_eq!(said(&log), effects);
        let schedule = only(&client).await;
        assert_eq!((schedule.skipped, schedule.is_running), (skipped, true));
        running.ends().await;
    }

    // One that waits for a person has not ended.
    let workflow = Begun::new("w")
        .step("a", async |cx: Cx<Log>, minute: u32| {
            say(&cx, format!("held {minute}"));
            Err::<u32, _>(Failure::unknown("who knows"))
        })
        .build();
    let client = Client::new(store());
    let log = Log::default();
    let running = run(Runner::new(
        &client,
        log.clone(),
        flows(&workflow, every(1)),
    ));
    sleep(seconds(3 * MINUTE)).await;
    assert_eq!(said(&log), "held 1");
    assert_eq!(only(&client).await.skipped, 2);
    // One that is gone has ended.
    let id = only(&client).await.last.unwrap();
    let decision = crate::operate::Decision::Happened(1.into());
    assert_eq!(client.settle(&id, "a", decision).await, Ok(true));
    client.purge("w", Duration::ZERO).await.unwrap();
    sleep(seconds(MINUTE)).await;
    assert_eq!(said(&log), "held 1, held 4");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sch_003_times_that_were_missed() {
    for (missed, down, effects) in [
        // Until 4:30.
        (Missed::Last, 200, "add 1, add 4, add 5"),
        (Missed::Skip, 200, "add 1, add 4, add 5"),
        // Until 5:50.
        (Missed::Last, 280, "add 1, add 4, add 6"),
        (Missed::Skip, 280, "add 1, add 6"),
    ] {
        let schedule = Schedule::cron("s", "1,2,4,5,6 * * * *", "UTC").missed(missed);
        let schedule = match down {
            280 => Schedule::cron("s", "1,2,4,6 * * * *", "UTC").missed(missed),
            _ => schedule,
        };
        let client = Client::new(store());
        let log = Log::default();
        let new = || {
            run(Runner::new(
                &client,
                log.clone(),
                flows(&quick(), schedule.clone()),
            ))
        };
        let running = new();
        sleep(seconds(40)).await;
        running.ends().await;
        sleep(seconds(down)).await;
        let running = new();
        sleep(seconds(50)).await;
        assert_eq!(said(&log), effects, "{missed:?} after {down}");
        assert_eq!(only(&client).await.skipped, 0);
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn sch_005_one_rule_at_a_time() {
    // A deployment, one process after the other, and the way back.
    let client = Client::new(store());
    let log = Log::default();
    let new = |minutes| {
        let runner = Runner::new(&client, log.clone(), flows(&quick(), every(minutes)));
        run(runner)
    };
    let (old, other) = (new(1), new(1));
    sleep(seconds(40)).await;
    let one = new(5);
    old.ends().await;
    sleep(seconds(MINUTE)).await;
    assert_eq!(only(&client).await.cron, "*/1 * * * *");
    assert_eq!(said(&log), "add 1, add 2");
    let two = new(5);
    other.ends().await;
    // An old process that starts once more changes nothing.
    sleep(seconds(10)).await;
    let late = new(1);
    sleep(seconds(6 * MINUTE)).await;
    let schedule = only(&client).await;
    assert_eq!((&*schedule.cron, minute(&schedule)), ("*/5 * * * *", 10));
    assert_eq!(said(&log), "add 1, add 2, add 5");
    one.ends().await;
    two.ends().await;
    sleep(seconds(MINUTE)).await;
    assert_eq!(only(&client).await.cron, "*/1 * * * *");
    assert_eq!(said(&log), "add 1, add 2, add 5, add 9");
    late.ends().await;
}

/// The change comes just when the other rule was due.
#[tokio::test(start_paused = true)]
async fn sch_005_no_time_is_lost_between_two_rules() {
    let client = Client::new(store());
    let log = Log::default();
    let at = |minute: u32| Schedule::cron("s", &format!("{minute} 0 * * *"), "UTC");
    let running = run(Runner::new(&client, log.clone(), flows(&quick(), at(3))));
    sleep(seconds(2 * MINUTE)).await;
    // It is 0:02:30. The other one comes at 0:03:50, and its time is 0:03.
    running.dies().await;
    sleep(seconds(80)).await;
    let schedule = at(3).overlap(Overlap::Start);
    let running = run(Runner::new(&client, log.clone(), flows(&quick(), schedule)));
    sleep(seconds(10)).await;
    assert_eq!(said(&log), "add 3");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sch_006_a_store_that_takes_nothing_new() {
    for (mode, missed) in [
        (Mode::Draining, Missed::Last),
        (Mode::Draining, Missed::Skip),
        (Mode::Stopped, Missed::Last),
        (Mode::Stopped, Missed::Skip),
    ] {
        let client = Client::new(store());
        let log = Log::default();
        let schedule = Schedule::cron("s", "1,2,4,5 * * * *", "UTC");
        let flows = flows(&quick(), schedule.missed(missed));
        let running = run(Runner::new(&client, log.clone(), flows));
        sleep(seconds(40)).await;
        client.set_mode(mode, "why").await.unwrap();
        sleep(seconds(3 * MINUTE)).await;
        assert_eq!(said(&log), "add 1");
        assert_eq!(minute(&only(&client).await), 2, "it stands");
        // Not at a time when a runner looks anyway.
        sleep(seconds(2)).await;
        client.set_mode(Mode::Open, "why").await.unwrap();
        sleep(seconds(1)).await;
        assert_eq!(said(&log), "add 1, add 4");
        sleep(seconds(7)).await;
        sleep(seconds(MINUTE)).await;
        assert_eq!(said(&log), "add 1, add 4, add 5");
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn sch_007_somebody_holds_it() {
    let client = Client::new(store());
    let log = Log::default();
    let red = every(2).tenant("red");
    let running = run(Runner::new(&client, log.clone(), flows(&quick(), red)));
    sleep(seconds(100)).await;
    assert_eq!(said(&log), "add 2");
    let kim = client.by(Caller::new("kim"));
    let mut red = Caller::new("lee");
    red.tenant = Some("red".into());
    let mut bot = Caller::new("bot");
    bot.agent = true;
    let missing = Err(ActError::Store(StoreError::NotFound));
    for (caller, name, reason, answer) in [
        (red, "s", "why", Err(ActError::Forbidden)),
        (bot, "s", "why", Err(ActError::Forbidden)),
        (Caller::new("kim"), "t", "why", missing.clone()),
    ] {
        let client = client.by(caller);
        assert_eq!(client.hold_schedule(name, reason).await, answer);
        assert_eq!(client.release_schedule(name).await, answer);
        assert_eq!(client.delete_schedule(name).await, answer);
    }
    let without = kim.hold_schedule("s", " ").await;
    assert!(matches!(without, Err(ActError::NotApplicable(_))));
    kim.hold_schedule("s", "the bank is closed").await.unwrap();
    let schedule = only(&client).await;
    assert!(schedule.is_held);
    assert_eq!(schedule.by.unwrap().subject, "kim");
    assert_eq!(schedule.reason.as_deref(), Some("the bank is closed"));
    let mut red = Caller::new("lee");
    red.tenant = Some("red".into());
    let seen = only(&client.by(red)).await;
    assert_eq!((seen.is_held, seen.by, seen.reason), (true, None, None));
    sleep(seconds(5 * MINUTE)).await;
    assert_eq!(said(&log), "add 2");
    // It is 0:07:12, and not a time when a runner looks anyway.
    sleep(seconds(2)).await;
    client.release_schedule("s").await.unwrap();
    sleep(seconds(1)).await;
    let schedule = only(&client).await;
    assert_eq!((schedule.is_held, minute(&schedule)), (false, 8));
    assert_eq!(said(&log), "add 2", "nothing is made up for");
    sleep(seconds(57)).await;
    assert_eq!(said(&log), "add 2, add 8");
    running.ends().await;
}

/// A runner has seen that it is time, and is too late: the schedule is not what
/// it was any more.
pub(crate) async fn a_start_that_comes_too_late<S: Store>(store: &S) {
    let client = Client::new(store.clone());
    let workflow = quick();
    let first = Advance {
        name: "s".into(),
        workflow: "w".into(),
        rule: Rule {
            cron: "* * * * *".into(),
            zone: "UTC".into(),
            overlap: Overlap::Skip,
            missed: Missed::Last,
            tenant: None,
        },
        fingerprint: "one".into(),
        before: None,
        next: Time(NOW),
        last: None,
        skips: false,
    };
    assert_eq!(store.set_schedule(&first).await, Ok(true));
    assert_eq!(store.set_schedule(&first).await, Ok(false), "it is there");
    let next = |before: (&str, Option<i64>)| Advance {
        before: Some((before.0.into(), before.1.map(Time))),
        next: Time(NOW + 60_000),
        last: Some("x".into()),
        ..first.clone()
    };
    let start = async |before| {
        let new = client.prepare(&workflow.plan, "x", &1, true).await.unwrap();
        let mut change = new.change();
        let advance = next(before);
        let is_set = store.set_schedule(&advance).await.unwrap();
        change.beside.push(Beside::Advance(Box::new(advance)));
        _ = store.append(None, &change).await.unwrap();
        let has_started = store.load(None, "x").await.unwrap().is_some();
        assert!(!is_set && !has_started, "{before:?}");
    };
    start(("two", Some(NOW))).await;
    start(("one", Some(NOW + 1))).await;
    start(("one", None)).await;
    client.hold_schedule("s", "why").await.unwrap();
    start(("one", Some(NOW))).await;
    client.release_schedule("s").await.unwrap();
    start(("one", Some(NOW))).await;
    let schedule = only(&client).await;
    assert_eq!((schedule.next, schedule.last), (None, None));
    let released = next(("one", None));
    assert_eq!(store.set_schedule(&released).await, Ok(true));
    assert_eq!(only(&client).await.last.as_deref(), Some("x"));
}

#[tokio::test]
async fn sch_007_a_start_that_comes_too_late() {
    a_start_that_comes_too_late(&store()).await;
}

#[tokio::test(start_paused = true)]
async fn sch_008_a_schedule_that_no_runner_has() {
    let client = Client::new(store());
    let log = Log::default();
    let running = run(Runner::new(&client, log.clone(), flows(&quick(), every(1))));
    sleep(seconds(40)).await;
    let deleted = client.delete_schedule("s").await;
    assert!(matches!(deleted, Err(ActError::NotApplicable(_))));
    running.ends().await;
    let flows = Flows::new().with(quick());
    let running = run(Runner::new(&client, log.clone(), flows));
    sleep(seconds(5 * MINUTE)).await;
    assert_eq!(said(&log), "add 1");
    let schedule = only(&client).await;
    assert_eq!((schedule.has_runner, minute(&schedule)), (false, 2));
    client.delete_schedule("s").await.unwrap();
    assert_eq!(client.schedules().await.unwrap(), []);
    let id = schedule.last.unwrap();
    assert!(client.store.load(None, &id).await.unwrap().is_some());
    running.ends().await;
}

/// What the code of the application does wrong stays visible.
#[tokio::test(start_paused = true)]
async fn an_input_that_cannot_be_made() {
    let client = Client::new(store());
    let log = Log::default();
    let good = Schedule::cron("good", "* * * * *", "UTC");
    let flows = flows(&quick(), good).schedule(every(1), &quick(), |_| panic!("no input"));
    let running = run(Runner::new(&client, log.clone(), flows));
    sleep(seconds(2 * MINUTE)).await;
    assert_eq!(said(&log), "add 1, add 2", "the other one is not disturbed");
    let all = client.schedules().await.unwrap();
    assert_eq!((minute(&all[1]), all[1].last.as_deref()), (1, None));
    running.ends().await;
}

#[test]
#[should_panic(expected = "which was not added")]
fn a_schedule_without_its_workflow() {
    _ = Flows::<Log>::new().schedule(every(1), &quick(), |_| 1);
}

#[test]
#[should_panic(expected = "two schedules")]
fn two_schedules_with_one_name() {
    _ = flows(&quick(), every(1)).schedule(every(2), &quick(), |_| 1);
}
