//! Whose executions they are: who may start them, do them again and delete them.
//! Those with a store are for any one.

use super::tests::{Begun, Log, Whole, add, load, refuse, run, seconds};
use super::{Flows, Runner};
use crate::caller::{Caller, Delegation};
use crate::client::{self, Client, End, Outcome, StartError};
use crate::flow::{Flow, node};
use crate::machine::record::{Record, Started};
use crate::machine::view::Phase;
use crate::operate::{ActError, Action, Decision};
use crate::signal::Signal;
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{Call, Change, MemoryStore, Store, StoreError};
use crate::upgrade::Upgrade;
use std::time::Duration;
use tokio::time::sleep;

fn who(name: &str, tenant: &str, roles: &[&str]) -> Caller {
    let mut caller = Caller::new(name);
    caller.tenant = Some(tenant.to_owned()).filter(|tenant| !tenant.is_empty());
    caller.roles = roles.iter().map(|role| (*role).to_owned()).collect();
    caller
}

async fn started<S: Store>(store: &S, id: &str) -> Started {
    match load(store, id).await.records.swap_remove(0) {
        Record::Started(started) => started,
        other => panic!("{other:?}"),
    }
}

fn guarded(name: &'static str) -> Whole {
    let clerk = |caller: &Caller, input: &u32| {
        *input < 10 || caller.roles.iter().any(|role| role == "clerk")
    };
    Begun::new(name).step("a", refuse).build().allow(clerk)
}

#[tokio::test(start_paused = true)]
async fn sta_005_who_may_start_it() {
    let workflow = guarded("w");
    let parent = Begun::new("p").child("c", &workflow).build();
    let stream = Flow::<Log, u32, u32, u32, node::Start>::new("s")
        .stream("items", |_, value: u32, _: crate::Items<u32>| async move {
            Ok::<u32, Failure>(value)
        })
        .build()
        .allow(|caller, _| caller.subject == "kim");
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new()
        .with(workflow.clone())
        .with(parent.clone())
        .with_stream(stream.clone());
    let runner = Runner::new(&client, Log::default(), flows);
    let local = runner.local();
    let running = run(runner);
    let (kim, clerk) = (who("kim", "", &[]), who("lee", "", &["clerk"]));
    let forbidden = Err(StartError::Forbidden);
    assert_eq!(
        client.by(kim.clone()).start(&workflow, "e", &10).await,
        forbidden
    );
    let run = local.by(kim.clone()).run(&workflow, "e", &10).await;
    assert_eq!(run.err(), forbidden.clone().err());
    let open = local.by(clerk.clone()).open(&stream, "s", &1).await;
    assert_eq!(open.err(), forbidden.clone().err());
    assert!(local.by(kim.clone()).open(&stream, "s", &1).await.is_ok());
    assert!(client.store.load(None, "e").await.unwrap().is_none());
    client
        .by(kim.clone())
        .start(&workflow, "small", &9)
        .await
        .unwrap();
    client
        .by(clerk.clone())
        .start(&workflow, "e", &10)
        .await
        .unwrap();
    client.wait(&workflow, "e").await.unwrap();
    // To do it again is to start it.
    let again = client.by(kim.clone()).restart(&workflow, "e", "f").await;
    assert_eq!(again, forbidden);
    client.by(clerk).restart(&workflow, "e", "f").await.unwrap();
    // Whoever may start the parent has the child as well.
    client.by(kim).start(&parent, "p", &10).await.unwrap();
    let end = client.wait(&parent, "p").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Failed { .. })), "{end:?}");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sta_006_what_has_failed_is_done_again() {
    const GO: Signal<u32> = Signal::new("go");
    let fails = Begun::new("w").step("a", refuse).build();
    let waits = Begun::new("v").wait_for(&GO, seconds(3600));
    let waits = waits.step("b", async |_: Cx<Log>, _| Ok(1)).build();
    let done = Begun::new("d").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let red = client.by(who("kim", "red", &[]));
    let flows = Flows::new()
        .with(fails.clone())
        .with(waits.clone())
        .with(done.clone());
    let running = run(Runner::new(&client, Log::default(), flows));
    red.start(&fails, "failed", &7).await.unwrap();
    red.start(&waits, "cancelled", &8).await.unwrap();
    red.start(&done, "done", &1).await.unwrap();
    sleep(seconds(1)).await;
    let not_yet = client.restart(&waits, "cancelled", "x").await;
    assert_eq!(not_yet, Err(StartError::NotApplicable));
    client.cancel("cancelled").await.unwrap();
    sleep(seconds(1)).await;

    // Somebody without a tenant does it; the execution stays in the tenant.
    let ops = client.by(who("ops", "", &[]));
    ops.restart(&fails, "failed", "failed-2").await.unwrap();
    ops.restart(&fails, "failed", "failed-2").await.unwrap();
    ops.restart(&waits, "cancelled", "cancelled-2")
        .await
        .unwrap();
    for (id, of, input) in [
        ("failed-2", "failed", "7"),
        ("cancelled-2", "cancelled", "8"),
    ] {
        let started = started(&client.store, id).await;
        assert_eq!(started.restarts.as_deref(), Some(of));
        assert_eq!(started.input.text(), input);
        assert_eq!(started.caller.actor(), Caller::new("ops").actor());
        assert_eq!(started.caller.tenant.as_deref(), Some("red"));
        assert_ne!(started.key, self::started(&client.store, of).await.key);
    }
    // An id that is there for something else, although with the same input.
    red.start(&fails, "other", &7).await.unwrap();
    let taken = ops.restart(&fails, "failed", "other").await;
    assert_eq!(taken, Err(StartError::IdTaken));

    let no = Err(StartError::NotApplicable);
    assert_eq!(client.restart(&done, "done", "x").await, no);
    let change = Change::of(
        load(&client.store, "failed").await,
        Vec::new(),
        Call::Nobody,
    );
    let mut closed = change.clone();
    closed.head.phase = Phase::Closed;
    client.store.append(None, &closed).await.unwrap();
    assert_eq!(client.restart(&fails, "failed", "x").await, no);
    let missing = Err(StartError::Store(StoreError::NotFound));
    assert_eq!(client.restart(&fails, "none", "x").await, missing);
    assert_eq!(client.restart(&done, "cancelled", "x").await, missing);
    let blue = client.by(who("kim", "blue", &[]));
    assert_eq!(blue.restart(&waits, "cancelled", "x").await, missing);
    assert_eq!(
        client.restart(&waits, "cancelled", "~x").await,
        Err(StartError::BadId)
    );
    running.ends().await;
}

/// The application and whoever looks after it do the same.
#[tokio::test(start_paused = true)]
async fn sta_006_a_new_version_does_again_what_an_old_one_did() {
    let old = Begun::new("w").step("a", refuse).build();
    let upgrade = Upgrade::from("1").input(|old: u32| match old {
        9 => Err("not nine".to_owned()),
        old => Ok(old * 100),
    });
    let new = Begun::new("w").version("2").upgrade(upgrade);
    let new = new.step("a", add).build().allow(|_, input| *input < 1000);
    let client = Client::new(MemoryStore::new());
    let running = run(Runner::new(
        &client,
        Log::default(),
        Flows::new().with(old.clone()),
    ));
    for (id, input) in [("e", 7), ("nine", 9), ("many", 10)] {
        client.start(&old, id, &input).await.unwrap();
        client.wait(&old, id).await.unwrap();
    }
    running.ends().await;

    let running = run(Runner::new(
        &client,
        Log::default(),
        Flows::new().with(new.clone()),
    ));
    let revision = load(&client.store, "e").await.revision;
    let new_id = "by-action".into();
    let kim = client.by(Caller::new("kim"));
    let acted = kim.act("e", revision, Action::Restart { new_id }, "again");
    acted.await.unwrap();
    client.restart(&new, "e", "by-function").await.unwrap();
    for id in ["by-action", "by-function"] {
        let outcome = client.wait(&new, id).await;
        assert_eq!(outcome, Ok(Outcome::Ended(End::Completed(701))));
    }
    // What it does not take, and what this caller may not start.
    let bad = client.restart(&new, "nine", "x").await;
    assert_eq!(bad, Err(StartError::BadInput));
    let forbidden = client.restart(&new, "many", "x").await;
    assert_eq!(forbidden, Err(StartError::Forbidden));
    running.ends().await;
}

/// Nobody knows then whether it has undone what it did.
#[tokio::test(start_paused = true)]
async fn sta_006_not_after_an_answer_that_came_too_late() {
    let workflow = Begun::new("w").step("a", refuse).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, Log::default(), flows));
    for (undo, answer, may_be) in [
        (false, "succeeded", false),
        (false, "unknown", false),
        (false, "refused", true),
        (false, "interrupted", true),
        (true, "succeeded", true),
    ] {
        let id = format!("{answer}-{undo}");
        client.start(&workflow, &id, &1).await.unwrap();
        client.wait(&workflow, &id).await.unwrap();
        let late = Record::Late {
            step: "a".into(),
            undo,
            attempt: 1,
            answer: answer.into(),
        };
        let late = Change::of(load(&client.store, &id).await, vec![late], Call::Nobody);
        client.store.append(None, &late).await.unwrap();

        let offers = client.explain(&id).await.unwrap().offers;
        let is_offered = offers.iter().any(|offer| offer.action == "restart");
        assert_eq!(is_offered, may_be, "{id}");
        let revision = load(&client.store, &id).await.revision;
        let new_id = format!("{id}-2");
        let act = client.act(&id, revision, Action::Restart { new_id }, "again");
        assert_eq!(act.await.is_ok(), may_be, "{id}");
        let again = client.restart(&workflow, &id, &format!("{id}-3")).await;
        let expected = match may_be {
            true => Ok(client::Started::New),
            false => Err(StartError::NotApplicable),
        };
        assert_eq!(again, expected, "{id}");
    }
    running.ends().await;
}

pub(crate) async fn a_store_for_tenants<S: Store>(store: &S) {
    let client = Client::new(store.clone());
    let workflow = Begun::new("w").step("a", add).build();
    let flows = Flows::new().with(workflow.clone());
    let runner = Runner::new(&client, Log::default(), flows.clone());
    let local = runner.local();
    let running = run(runner);
    let red = client.by(who("kim", "red", &[]));
    red.start(&workflow, "e", &1).await.unwrap();
    let done = Ok(Outcome::Ended(End::Completed(2)));
    assert_eq!(red.wait(&workflow, "e").await, done);

    let required = StoreError::TenantRequired;
    let start = client.start(&workflow, "f", &1).await;
    assert_eq!(start, Err(StartError::Store(required.clone())));
    let run = local.run(&workflow, "f", &1).await;
    assert_eq!(run, Err(StartError::Store(required.clone())));
    assert_eq!(client.wait(&workflow, "e").await, Err(required.clone()));
    assert_eq!(client.explain("e").await, Err(required.clone()));
    assert_eq!(client.check(&flows).await, Err(required.clone()));
    let refused = Err(ActError::Store(required));
    assert_eq!(client.cancel("e").await, refused);
    assert_eq!(client.set_mode(crate::Mode::Open, "why").await, refused);
    let old = Duration::ZERO;
    assert_eq!(client.purge("w", old).await.err(), refused.err());

    let all = client.across_tenants();
    assert_eq!(all.wait(&workflow, "e").await, done);
    all.start(&workflow, "f", &1).await.unwrap();
    let run = local.across_tenants().run(&workflow, "g", &1).await;
    assert_eq!(run, Ok(Outcome::Ended(End::Completed(2))));
    assert_eq!(all.set_mode(crate::Mode::Open, "why").await, Ok(()));
    // Whoever has a tenant does not get out of it, and another name forgets it.
    let missing = Err(StoreError::NotFound);
    let blue = client.by(who("kim", "blue", &[])).across_tenants();
    assert_eq!(blue.wait(&workflow, "e").await, missing);
    let other = all.by(who("ops", "", &[])).wait(&workflow, "e").await;
    assert_eq!(other, Err(StoreError::TenantRequired));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn sta_007_a_store_that_asks_for_a_tenant() {
    a_store_for_tenants(&MemoryStore::new().tenant_required()).await;
}

#[tokio::test(start_paused = true)]
async fn sta_008_what_a_credential_does_for_somebody_is_written_so() {
    async fn unknown(_: Cx<Log>, _: u32) -> Result<u32, Failure> {
        Err(Failure::unknown("?"))
    }
    const GO: Signal<u32> = Signal::new("go");
    let workflow = Begun::new("w").step("a", unknown);
    let workflow = workflow.wait_for(&GO, seconds(3600));
    let workflow = workflow.step("b", async |_: Cx<Log>, _| Ok(1)).build();
    let client = Client::new(MemoryStore::new());
    let scope = Delegation::in_tenants(["red"]).approvals();
    let desk = who("desk", "", &["admin"]);
    let of = |name: &str| {
        let person = desk.acting_for(&scope, name, Some("red"), &[]);
        client.by(person.unwrap())
    };
    let (kim, lee) = (of("kim"), of("lee"));
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(&client, Log::default(), flows));
    kim.start(&workflow, "e", &1).await.unwrap();
    kim.signal("e", &GO, &1).await.unwrap();
    let Ok(Outcome::Held(_)) = kim.wait(&workflow, "e").await else {
        panic!("it goes on");
    };
    let revision = kim.explain("e").await.unwrap().summary.revision;
    let action = Action::Settle {
        step: "a".into(),
        decision: Decision::Happened(1.into()),
    };
    kim.act("e", revision, action, "I looked").await.unwrap();
    // The scope is not in the journal, and a caller who is read has none.
    let read: Caller = serde_json::from_str(&serde_json::to_string(&lee.caller).unwrap()).unwrap();
    let without = client.by(read);
    let approve = without.act("e", revision + 1, Action::Approve, "").await;
    assert_eq!(approve, Err(ActError::Forbidden));
    lee.act("e", revision + 1, Action::Approve, "")
        .await
        .unwrap();
    kim.pause("e").await.unwrap();
    kim.cancel("e").await.unwrap();
    let end = kim.wait(&workflow, "e").await.unwrap();
    let Outcome::Ended(End::Cancelled { by }) = end else {
        panic!("{end:?}");
    };
    assert_eq!((&*by.subject, by.via.as_deref()), ("kim", Some("desk")));
    let mut seen = 0;
    for record in load(&client.store, "e").await.records {
        let by = match record {
            Record::Started(started) => started.caller.actor(),
            Record::Signalled { by, .. } => by.actor(),
            Record::Requested { by, .. } | Record::Proposed { by, .. } => by,
            Record::Settled {
                by, approved_by, ..
            } => {
                let approver = approved_by.unwrap();
                let approver = (&*approver.subject, approver.via.as_deref());
                assert_eq!(approver, ("lee", Some("desk")));
                by
            }
            _ => continue,
        };
        assert_eq!((&*by.subject, by.via.as_deref()), ("kim", Some("desk")));
        seen += 1;
    }
    assert_eq!(seen, 6);
    running.ends().await;
}

/// `count` tells how many executions there are.
pub(crate) async fn what_is_deleted<S: Store>(
    store: &S,
    many: usize,
    count: impl AsyncFn() -> usize,
) {
    const GO: Signal<u32> = Signal::new("go");
    let hour = seconds(3600);
    let child = Begun::new("child").step("a", add).build();
    let parent = Begun::new("w").child("c", &child).build();
    let waits = Begun::new("w").version("0").child("c", &child);
    let waits = waits
        .wait_for(&GO, hour)
        .step("b", async |_: Cx<Log>, _| Ok(1));
    let waits = waits.build();
    let client = Client::new(store.clone());
    let (red, blue) = (who("kim", "red", &[]), who("kim", "blue", &[]));
    let (red, blue) = (client.by(red), client.by(blue));
    let first = Flows::new().with(waits.clone()).with(child.clone());
    let running = run(Runner::new(&client, Log::default(), first));
    client.start(&waits, "waits", &1).await.unwrap();
    while load(store, "waits").await.head.step.as_deref() != Some("go") {
        sleep(Duration::from_millis(20)).await;
    }
    running.ends().await;
    let flows = Flows::new().with(parent.clone()).with(child.clone());
    let running = run(Runner::new(&client, Log::default(), flows));
    for (client, id) in [
        (&red, "red"),
        (&blue, "blue"),
        (&red, "late"),
        (&red, "part"),
    ] {
        client.start(&parent, id, &1).await.unwrap();
        client.wait(&parent, id).await.unwrap();
    }
    // One of a step that has not ended, and that nobody runs.
    client.start(&parent, "open", &1).await.unwrap();
    client.wait(&parent, "open").await.unwrap();
    let unknown = Begun::new("unknown").build();
    let new = client.prepare_any(&unknown.plan, "of-open", &1).await;
    let mut new = new.unwrap();
    new.started.parent = Some("open".into());
    client.write_start(new).await.unwrap();
    assert_eq!(count().await, 13);
    // An answer that came too late: to one of them, and to a child of another.
    let part = load(store, "part").await.records;
    let part = part.iter().find_map(|record| match record {
        Record::Began { child, .. } => child.clone(),
        _ => None,
    });
    for id in ["late", &part.unwrap()] {
        let late = Record::Late {
            step: "a".into(),
            undo: false,
            attempt: 1,
            answer: "succeeded".into(),
        };
        let late = Change::of(load(store, id).await, vec![late], Call::Nobody);
        store.append(None, &late).await.unwrap();
    }
    sleep(Duration::from_millis(50)).await;

    let old = Duration::from_millis(10);
    let mut bot = who("bot", "", &[]);
    bot.agent = true;
    let forbidden = Err(ActError::Forbidden);
    assert_eq!(client.by(bot).purge("w", old).await, forbidden);
    assert_eq!(client.purge("w", hour).await, Ok(0));
    assert_eq!(client.purge("other", old).await, Ok(0));
    // They belong to their parents.
    assert_eq!(client.purge("child", old).await, Ok(0));
    assert_eq!(red.purge("w", old).await, Ok(2));
    assert_eq!(count().await, 11);
    assert!(store.load(None, "red").await.unwrap().is_none());
    assert_eq!(client.purge("w", old).await, Ok(2));
    for id in ["waits", "late", "part", "open", "of-open"] {
        assert!(store.load(None, id).await.unwrap().is_some(), "{id}");
    }
    assert_eq!(count().await, 9);
    // The id begins anew.
    red.start(&parent, "red", &5).await.unwrap();
    let end = red.wait(&parent, "red").await;
    assert_eq!(end, Ok(Outcome::Ended(End::Completed(6))));

    let mut wait = Vec::new();
    for one in 0..many {
        client
            .start(&child, &format!("many-{one}"), &1)
            .await
            .unwrap();
        wait.push(format!("many-{one}"));
    }
    for id in wait {
        client.wait(&child, &id).await.unwrap();
    }
    sleep(Duration::from_millis(50)).await;
    let gone = client.purge("child", old).await;
    assert_eq!(gone, Ok(many as u64));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn ops_009_what_ended_long_ago_is_deleted() {
    let store = MemoryStore::new();
    let count = async || store.count().await;
    what_is_deleted(&store, 5, count).await;
}
