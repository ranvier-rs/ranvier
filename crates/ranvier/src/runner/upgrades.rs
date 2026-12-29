//! The rules of `docs/spec/changing.md` about other definitions.

use super::tests::{
    Begun, Log, Whole, add, held, load, refuse, run, runner, said, say, seconds, slowly, take_back,
};
use super::{Flows, ReplaceError, Runner};
use crate::caller::Caller;
use crate::client::{Client, End, Outcome, StartError};
use crate::flow::{Choice, Flow, StreamWorkflow, Workflow, node};
use crate::machine::plan::Retry;
use crate::machine::record::Record;
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::operate::ActError;
use crate::signal::{Answer, Signal};
use crate::step::{Cx, Failure};
use crate::store::{MemoryStore, Store};
use crate::stream::Items;
use crate::upgrade::Upgrade;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::sleep;

const NO_RUNNER: &str = "no runner has its definition, and the one of this build is not newer";

type Texts = Flow<Log, String, String, String, node::Start>;
type Text = Workflow<Log, String, String>;

fn completed<T>(value: T) -> Outcome<T> {
    Outcome::Ended(End::Completed(value))
}

async fn wait<S: Store>(client: &Client<S>, workflow: &Whole) -> Outcome<u32> {
    client.wait(workflow, "e").await.unwrap()
}

/// Takes a text and says it.
async fn tell(cx: Cx<Log>, value: String) -> Result<String, Failure> {
    say(&cx, format!("tell {value}"));
    Ok(value)
}

async fn untell(cx: Cx<Log>, before: String, value: String) -> Result<(), Failure> {
    say(&cx, format!("untell {before} {value}"));
    Ok(())
}

/// The execution `e` has done the steps before `stop`, which waits for a
/// signal, and the runner is gone.
async fn come_to_a_stop<I: crate::Data, O: crate::Data>(
    client: &Client<MemoryStore>,
    log: &Log,
    workflow: &Workflow<Log, I, O>,
    input: &I,
) {
    client.start(workflow, "e", input).await.unwrap();
    let flows = Flows::new().with(workflow.clone());
    let running = run(Runner::new(client, log.clone(), flows));
    sleep(seconds(1)).await;
    assert_eq!(load(&client.store, "e").await.head.phase, Phase::Waiting);
    running.ends().await;
}

fn tenant_of(tenant: &str) -> Caller {
    let mut caller = Caller::new("kim");
    caller.tenant = Some(tenant.into());
    caller
}

const STOP: Signal<u32> = Signal::new("stop");

fn text_runner(client: &Client<MemoryStore>, log: &Log, workflow: &Text) -> super::tests::Running {
    let flows = Flows::new().with(workflow.clone());
    run(Runner::new(client, log.clone(), flows))
}

#[tokio::test(start_paused = true)]
async fn upg_001_a_later_definition_takes_over_when_the_old_one_is_gone() {
    let one = Begun::new("w").step("a", slowly).step("b", add).build();
    let two = Begun::new("w")
        .step("a", slowly)
        .step("c", add)
        .step("d", add)
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let old = run(runner(&client.store, &log, &one));
    client.start(&one, "e", &1).await.unwrap();
    sleep(seconds(1)).await;
    // Both are there during a deployment.
    let new = run(runner(&client.store, &log, &two));
    sleep(seconds(5)).await;
    old.ends().await;
    assert_eq!(wait(&client, &two).await, completed(4));
    assert_eq!(said(&log), "begin, end, add 2, add 3");
    let loaded = load(&client.store, "e").await;
    assert_eq!(loaded.head.plan, two.plan.fingerprint());
    let adopted = |record: &&Record| matches!(record, Record::Adopted { .. });
    assert_eq!(loaded.records.iter().filter(adopted).count(), 1);

    // While the old one lives, its executions are its own.
    let old = run(runner(&client.store, &log, &one));
    client.start(&one, "f", &1).await.unwrap();
    assert_eq!(client.wait(&one, "f").await, Ok(completed(3)));
    old.ends().await;
    new.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_001_an_older_definition_does_not_take_over() {
    let one = Begun::new("w").step("a", add).build();
    let two = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    run(runner(&client.store, &log, &one)).ends().await;
    run(runner(&client.store, &log, &two)).ends().await;
    client.start(&two, "e", &1).await.unwrap();
    let old = run(runner(&client.store, &log, &one));
    sleep(seconds(50)).await;
    assert_eq!(load(&client.store, "e").await.head.phase, Phase::Ready);
    sleep(seconds(20)).await;
    assert_eq!(wait(&client, &one).await, held("", NO_RUNNER));
    assert_eq!(load(&client.store, "e").await.records.len(), 1);
    // It is looked at every minute, and still nobody has its definition.
    sleep(seconds(300)).await;
    assert_eq!(wait(&client, &one).await, held("", NO_RUNNER));

    // Its own one is back.
    let new = run(runner(&client.store, &log, &two));
    sleep(seconds(65)).await;
    assert_eq!(wait(&client, &two).await, completed(3));
    new.ends().await;
    old.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_001_the_attempt_of_a_dead_runner_is_lost() {
    let one = Begun::new("w").step("a", slowly).build();
    let two = Begun::new("w").step("a", slowly).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&one, "e", &1).await.unwrap();
    let old = run(runner(&client.store, &log, &one));
    sleep(seconds(1)).await;
    old.dies().await;
    let new = run(runner(&client.store, &log, &two));
    sleep(seconds(40)).await;
    assert_eq!(wait(&client, &two).await, held("a", "the runner was lost"));
    assert_eq!(said(&log), "begin");
    new.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_003_from_version_to_version() {
    let first = Begun::new("w")
        .step("a", add)
        .wait_for(&STOP, seconds(3600));
    let first = first
        .step("b", async |_, (value, _): (u32, Option<Answer<u32>>)| {
            Ok(value)
        })
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &first, &1).await;

    // Version 2 made a text of it, and version 3 another one.
    let third = |upgrades: &[&'static str]| {
        let flow = Flow::<Log, u32, u32, u32, node::Start>::new("w").version("3");
        let flow = flow.step("a", async |cx: Cx<Log>, value| {
            say(&cx, "never");
            Ok(format!("{value}"))
        });
        let flow = flow.wait_for(&STOP, seconds(3600));
        let flow = flow.step(
            "b",
            async |cx, (value, _): (String, Option<Answer<u32>>)| {
                say(&cx, value);
                Ok(3)
            },
        );
        let upgrade = |from: &&'static str| match *from {
            "1" => Upgrade::from("1").value("a", |value: u32| Ok(format!("two {value}"))),
            _ => Upgrade::from("2").value("a", |value: String| Ok(format!("three {value}"))),
        };
        upgrades
            .iter()
            .map(upgrade)
            .fold(flow, Flow::upgrade)
            .build()
    };
    client.signal("e", &STOP, &1).await.unwrap();
    let none = run(runner(&client.store, &log, &third(&["2"])));
    sleep(seconds(70)).await;
    let why = "there is no upgrade from its version \"1\"";
    assert_eq!(wait(&client, &third(&[])).await, held("stop", why));
    none.ends().await;

    let both = run(runner(&client.store, &log, &third(&["1", "2"])));
    sleep(seconds(65)).await;
    assert_eq!(wait(&client, &third(&[])).await, completed(3));
    assert_eq!(said(&log), "add 1, three two 2");
    both.ends().await;
}

/// Version 1, which counts, and version 2, which has texts, other names, and
/// other steps.
fn versions(ends_well: bool) -> (Whole, Text) {
    let one = Begun::new("w")
        .step("check", add)
        .step("charge", add)
        .undo(take_back)
        .step("audit", add)
        .wait_for(&STOP, seconds(3600))
        .step("last", async |_, (value, _): (u32, Option<Answer<u32>>)| {
            Ok(value)
        })
        .build();
    let text = |value: u32| Ok(format!("v{value}"));
    let two = Texts::new("w")
        .version("2")
        .step("check", tell)
        .step("limit", tell)
        .undo(untell)
        .step("pay", tell)
        .undo(untell)
        .wait_for(&STOP, seconds(3600))
        .step(
            "last",
            move |cx, (value, answer): (String, Option<Answer<u32>>)| async move {
                say(
                    &cx,
                    format!("last {value} {}", answer.map_or(0, |it| it.value)),
                );
                match ends_well {
                    true => Ok(value),
                    false => Err(Failure::refused("no")),
                }
            },
        )
        .upgrade(
            Upgrade::from("1")
                .input(text)
                .value("check", text)
                .inserted("limit", |value: String| Ok(format!("limited {value}")))
                .renamed("charge", "pay")
                .value("charge", text)
                .removed("audit"),
        )
        .build();
    (one, two)
}

#[tokio::test(start_paused = true)]
async fn upg_004_and_all_that_follows_has_the_values_of_the_new_version() {
    let (one, two) = versions(false);
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &one, &1).await;
    let key = |records: &[Record], name: &str| {
        let keys = records.iter().find_map(|record| match record {
            Record::Began { step, key, .. } if step == name => Some(key.clone()),
            _ => None,
        });
        keys.unwrap()
    };
    let before = load(&client.store, "e").await.records;
    let running = text_runner(&client, &log, &two);
    client.signal("e", &STOP, &7).await.unwrap();
    let outcome = client.wait(&two, "e").await.unwrap();
    assert!(
        matches!(outcome, Outcome::Ended(End::Failed { .. })),
        "{outcome:?}"
    );
    // What was removed gave 4, but the one before it is the last one now. What
    // was inserted was never done, and is not undone.
    let expected = "add 1, add 2, add 3, last v3 7, untell limited v2 v3";
    assert_eq!(said(&log), expected);
    running.ends().await;
    let after = load(&client.store, "e").await.records;
    assert_eq!(after[..before.len()], before);
    assert_eq!(key(&after, "charge"), key(&before, "charge"));
}

#[tokio::test(start_paused = true)]
async fn upg_006_the_journal_is_read_without_the_upgrade() {
    let (one, two) = versions(true);
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &one, &1).await;
    client.signal("e", &STOP, &7).await.unwrap();
    let running = text_runner(&client, &log, &two);
    assert_eq!(client.wait(&two, "e").await, Ok(completed("v3".to_owned())));
    running.ends().await;
    let mut loaded = load(&client.store, "e").await;
    let folded = crate::store::read(&client.store, None, &mut loaded)
        .await
        .unwrap();
    let lane = &folded.state.root;
    let outputs = (1..=5).map(|node| lane.input_of(node).text().to_owned());
    let expected = [r#""v2""#, r#""limited v2""#, r#""v3""#];
    assert_eq!(outputs.take(3).collect::<Vec<_>>(), expected);
    assert_eq!(lane.input.text(), r#""v1""#);
}

#[tokio::test(start_paused = true)]
async fn upg_005_what_is_gone_and_had_an_undo_cannot_be_left_behind() {
    let one = Begun::new("w")
        .step("a", add)
        .undo(take_back)
        .wait_for(&STOP, seconds(3600));
    let one = one
        .step("b", async |_, (value, _): (u32, Option<Answer<u32>>)| {
            Ok(value)
        })
        .build();
    let two = Begun::new("w").version("2").wait_for(&STOP, seconds(3600));
    let two = two.step("b", async |_, (value, _): (u32, Option<Answer<u32>>)| {
        Ok(value)
    });
    let two = two.upgrade(Upgrade::from("1").removed("a")).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &one, &1).await;
    let misfits = client.check(&Flows::new().with(two)).await.unwrap();
    let why = "it may have to be undone, and the new definition is without it";
    assert_eq!(misfits.unfit[0].to_string(), format!("w e at a: {why}"));
}

/// What `check` says while the step `a` of `one` is under way, if the new
/// version is without it.
async fn without_a<O: crate::Data>(one: &Workflow<Log, u32, O>) -> Option<String> {
    let two = Begun::new("w").version("2").step("b", add);
    let two = two.upgrade(Upgrade::from("1").removed("a")).build();
    let client = Client::new(MemoryStore::new());
    client.start(one, "e", &1).await.unwrap();
    let flows = Flows::new().with(one.clone());
    let running = run(Runner::new(&client, Log::default(), flows));
    sleep(seconds(1)).await;
    let flows = Flows::new().with(two);
    let misfits = client.check(&flows).await.unwrap();
    running.ends().await;
    let mut unfit = misfits.unfit.into_iter();
    let unfit = unfit.find(|unfit| unfit.execution == "e");
    unfit.map(|unfit| unfit.reason)
}

#[tokio::test(start_paused = true)]
async fn upg_005_what_is_gone_while_it_is_under_way() {
    let alone = Begun::new("w").step("a", slowly).build();
    assert_eq!(without_a(&alone).await, None);

    let undone = Begun::new("w").step("a", slowly).undo(take_back).build();
    let why = "it may have to be undone, and the new definition is without it";
    assert_eq!(without_a(&undone).await.as_deref(), Some(why));

    let child = Begun::new("child").step("s", slowly).build();
    let waits = Begun::new("w").child("a", &child).build();
    let why = "its execution goes on, and nobody would wait for it";
    assert_eq!(without_a(&waits).await.as_deref(), Some(why));

    // A stream that has noted how far it has come.
    async fn marks(_: Cx<Log>, count: u32, items: Items<u32, u32>) -> Result<u32, Failure> {
        items.send(count).await?;
        items.mark(1).await?;
        sleep(seconds(10)).await;
        Ok(count)
    }
    let one: StreamWorkflow<Log, u32, u32, u32> = Begun::new("w").stream("a", marks).build();
    let two = Begun::new("w").version("2").step("b", add);
    let two = two.upgrade(Upgrade::from("1").removed("a")).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with_stream(one.clone());
    let runner = Runner::new(&client, Log::default(), flows);
    let local = runner.local();
    let running = run(runner);
    let mut open = local.open(&one, "e", &1).await.unwrap();
    assert_eq!(open.next().await, Some(1));
    sleep(seconds(1)).await;
    let misfits = client.check(&Flows::new().with(two)).await.unwrap();
    let why = "it is done in part, and the new definition is without it";
    assert_eq!(misfits.unfit[0].to_string(), format!("w e at a: {why}"));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_005_a_step_that_was_inserted_ahead_is_done() {
    let one = Begun::new("w").step("a", slowly).step("b", add).build();
    let two = Begun::new("w")
        .version("2")
        .step("a", slowly)
        .step("new", add)
        .step("b", add);
    let never = |_: u32| Err::<u32, _>("never".to_owned());
    let two = two
        .upgrade(Upgrade::from("1").inserted("new", never))
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&one, "e", &1).await.unwrap();
    let old = run(runner(&client.store, &log, &one));
    sleep(seconds(1)).await;
    old.ends().await;
    let new = run(runner(&client.store, &log, &two));
    assert_eq!(wait(&client, &two).await, completed(4));
    assert_eq!(said(&log), "begin, end, add 2, add 3");
    new.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_007_values_that_do_not_go_into_the_new_version() {
    type Lists = Flow<Log, u32, u32, u32, node::Start>;
    let lane = || Begun::new("lane").step("s", add).build();
    let list = async |_: Cx<Log>, count: u32| Ok::<_, Failure>(vec![count; 3]);
    let last = async |_: Cx<Log>, (all, _): (Vec<u32>, Option<Answer<u32>>)| {
        Ok::<_, Failure>(all.len() as u32)
    };
    let of = |version: &'static str, upgrade: Option<Upgrade>| {
        let flow = Lists::new("w")
            .version(version)
            .step("list", list)
            .each("all", 2, lane());
        let flow = flow.wait_for(&STOP, seconds(3600)).step("last", last);
        upgrade.into_iter().fold(flow, Flow::upgrade).build()
    };
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &of("1", None), &1).await;

    let from = || Upgrade::from("1");
    let unread = "the new definition cannot read a value it needs";
    for (upgrade, step, why) in [
        (
            from().value("list", |_: Vec<u32>| Err::<u32, _>("odd".into())),
            "list",
            "odd",
        ),
        (
            from().value("list", |list: Vec<u32>| Ok(list[9])),
            "list",
            "the function for the value panicked",
        ),
        (
            from().value("list", |list: String| Ok(list)),
            "list",
            "the value of the old version cannot be read",
        ),
        (
            from().value("list", |_: Vec<u32>| Ok("x".repeat(2 << 20))),
            "list",
            "the new value is too large",
        ),
        (
            from().value("list", |list: Vec<u32>| Ok(list[1..].to_vec())),
            "all",
            "its list has another number of items in the new version",
        ),
        (
            from().value("all/*/s", |_: u32| Ok("text".to_owned())),
            "last",
            unread,
        ),
    ] {
        let new = of("2", Some(upgrade));
        let misfits = client.check(&Flows::new().with(new.clone())).await.unwrap();
        let found: Vec<_> = misfits.unfit.iter().map(ToString::to_string).collect();
        assert_eq!(found, [format!("w e at {step}: {why}")]);
    }
    let before = load(&client.store, "e").await.records.len();
    let bad = of(
        "2",
        Some(from().value("all/*/s", |_: u32| Ok("text".to_owned()))),
    );
    client.signal("e", &STOP, &1).await.unwrap();
    let running = run(runner(&client.store, &log, &bad));
    sleep(seconds(1)).await;
    assert_eq!(wait(&client, &bad).await, held("last", unread));
    assert_eq!(
        load(&client.store, "e").await.records.len(),
        before + 1,
        "the signal"
    );
    running.ends().await;
    let good = of(
        "2",
        Some(from().value("all/*/s", |value: u32| Ok(value * 2))),
    );
    let running = run(runner(&client.store, &log, &good));
    sleep(seconds(65)).await;
    assert_eq!(wait(&client, &good).await, completed(3));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_008_a_late_answer_of_another_version() {
    async fn long(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        say(&cx, "begin");
        sleep(seconds(60)).await;
        Ok(value)
    }
    for (version, is_taken) in [("1", true), ("2", false)] {
        let one = Begun::new("w").step("a", long).build();
        let two = Begun::new("w")
            .version(version)
            .step("a", long)
            .step("b", add);
        let two = match is_taken {
            true => two.build(),
            false => two.upgrade(Upgrade::from("1")).build(),
        };
        let client = Client::new(MemoryStore::new());
        let log = Log::default();
        let (fate, old) = super::tests::cut_off(&client.store, &log, &one);
        client.start(&one, "e", &1).await.unwrap();
        sleep(seconds(1)).await;
        fate.is_cut_off.store(true, Ordering::SeqCst);
        let new = run(runner(&client.store, &log, &two));
        sleep(seconds(40)).await;
        assert_eq!(wait(&client, &two).await, held("a", "the runner was lost"));
        sleep(seconds(30)).await;
        // The value may mean something else there.
        let outcome = wait(&client, &two).await;
        let records = load(&client.store, "e").await.records;
        let late = |record: &Record| matches!(record, Record::Late { .. });
        assert_eq!(records.iter().any(late), !is_taken);
        assert_eq!(outcome == completed(2), is_taken, "{outcome:?}");
        old.ends().await;
        new.ends().await;
    }
}

#[test]
fn upg_009_an_upgrade_that_cannot_be() {
    fn flow() -> Flow<Log, u32, u32, u32, node::Lanes> {
        let lane = |name| Begun::new(name).step("s", add).build();
        let choice = Choice::when(|_: &u32| true, lane("x")).otherwise(lane("y"));
        let flow = Begun::new("w")
            .version("3")
            .step("a", add)
            .or_else("b", add);
        flow.choose("pick", choice)
    }
    let panics = |upgrades: &[Upgrade]| {
        let upgrades = upgrades.to_vec();
        let build = move || drop(upgrades.into_iter().fold(flow(), Flow::upgrade).build());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
        caught
            .err()
            .map(|panic| *panic.downcast::<String>().unwrap())
    };
    let from = |version| Upgrade::from(version);
    let same = |value: u32| Ok::<u32, String>(value);
    assert_eq!(panics(&[from("1"), from("2")]), None);
    let fits = from("2")
        .renamed("old", "a")
        .renamed("instead", "b")
        .renamed("pick/z", "x")
        .value("pick/z/s", same)
        .inserted("pick/y/s", same)
        .removed("gone");
    assert_eq!(panics(std::slice::from_ref(&fits)), None);
    // What a later version removes or renames is no longer in the definition.
    let before = from("1").renamed("older", "old").value("before", same);
    let after = fits.clone().removed("before");
    assert_eq!(panics(&[before, after]), None);

    let speaks = |of: &str, what: &str, now: &str| {
        let version = "the upgrade of \"w\" from \"2\"";
        Some(format!(
            "{version} speaks of {of:?}, but the definition has no {what} {now:?}"
        ))
    };
    let wrong = [
        (
            from("2").renamed("old", "c"),
            speaks("old", "step or lane", "c"),
        ),
        (from("2").value("c", same), speaks("c", "step", "c")),
        (
            from("2").value("pick", same),
            speaks("pick", "step", "pick"),
        ),
        (
            from("2").value("pick/x", same),
            speaks("pick/x", "step", "pick/x"),
        ),
        (
            from("2").inserted("pick/z/s", same),
            speaks("pick/z/s", "step", "pick/z/s"),
        ),
        (
            from("2").position("a", same),
            speaks("a", "repeated step or stream", "a"),
        ),
        (
            from("2").value("a", same).removed("a"),
            Some("the upgrade of \"w\" from \"2\" removes \"a\" and changes it".to_owned()),
        ),
        (
            from("3"),
            Some("\"w\" has two ways on from version \"3\"".to_owned()),
        ),
    ];
    for (upgrade, why) in wrong {
        assert_eq!(panics(&[upgrade]), why);
    }
    let twice = Some("\"w\" has two ways on from version \"1\"".to_owned());
    assert_eq!(panics(&[from("1"), from("1")]), twice);

    let lane = || {
        Begun::new("lane")
            .version("2")
            .step("s", add)
            .upgrade(from("1"))
            .build()
    };
    let all = || drop(Begun::new("w").all("all", (lane(), Begun::new("x").build())));
    assert!(std::panic::catch_unwind(all).is_err());
    let choose =
        || drop(Begun::new("w").choose("c", Choice::when(|_| true, lane()).otherwise(lane())));
    assert!(std::panic::catch_unwind(choose).is_err());
}

#[tokio::test(start_paused = true)]
async fn upg_010_a_check_before_a_deployment() {
    let one = Begun::new("w").step("a", slowly).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let of = |tenant: &str| client.by(tenant_of(tenant));
    of("red").start(&one, "e", &1).await.unwrap();
    of("blue").start(&one, "f", &1).await.unwrap();
    client.start(&one, "done", &1).await.unwrap();
    client.cancel("done").await.unwrap();
    let running = run(runner(&client.store, &log, &one));
    sleep(seconds(1)).await;

    let same = Flows::new().with(one.clone());
    let checked = client.check(&same).await.unwrap();
    assert_eq!((checked.fit, checked.unfit.len()), (2, 0));
    let missing: Flows<Log> = Flows::new();
    assert_eq!(client.check(&missing).await.unwrap().unfit.len(), 2);
    let own = of("red").check(&missing).await.unwrap().unfit;
    assert_eq!((own.len(), &*own[0].execution), (1, "e"));

    // The same shape, but another type, which only a version would say.
    let other = Flow::<Log, String, String, String, node::Start>::new("w");
    let other = other.step("a", tell).step("b", tell).build();
    assert_eq!(other.plan.fingerprint(), one.plan.fingerprint());
    let checked = client.check(&Flows::new().with(other)).await.unwrap();
    assert_eq!(checked.unfit.len(), 2);
    let revision = load(&client.store, "e").await.revision;
    assert_eq!((revision, said(&log).as_str()), (2, "begin, begin"));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn upg_011_going_back_to_an_older_build() {
    let one = Begun::new("w").step("a", add).build();
    let two = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    run(runner(&client.store, &log, &one)).ends().await;
    run(runner(&client.store, &log, &two)).ends().await;
    client.start(&two, "e", &1).await.unwrap();
    let old = run(runner(&client.store, &log, &one));
    sleep(seconds(70)).await;
    assert_eq!(wait(&client, &one).await, held("", NO_RUNNER));

    let mut bot = Caller::new("bot");
    bot.agent = true;
    for caller in [tenant_of("red"), bot] {
        let preferred = client.by(caller).prefer(&one).await;
        assert_eq!(preferred, Err(ActError::Forbidden));
    }
    client.prefer(&one).await.unwrap();
    sleep(seconds(65)).await;
    assert_eq!(wait(&client, &one).await, completed(2));
    old.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_001_other_retries_hold_at_once() {
    async fn fails(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
        say(&cx, format!("{}", cx.attempt()));
        Err(Failure::temporary("busy"))
    }
    let of = |retry| Begun::new("w").step("a", fails).retry(retry).build();
    let patient = of(Retry::attempts(1000).every(seconds(10)));
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let runner = runner(&client.store, &log, &patient);
    let (handle, local) = (runner.handle(), runner.local());
    let running = run(runner);
    client.start(&patient, "e", &1).await.unwrap();
    sleep(seconds(15)).await;
    assert_eq!(said(&log), "1, 2");
    // The definition is the same one, whoever starts with which.
    handle.replace(&of(Retry::attempts(3))).await.unwrap();
    let failed = wait(&client, &patient).await;
    assert!(
        matches!(failed, Outcome::Ended(End::Failed { .. })),
        "{failed:?}"
    );
    assert_eq!(said(&log), "1, 2, 3");
    local.run(&patient, "f", &1).await.unwrap();
    assert_eq!(said(&log), "1, 2, 3, 1, 2, 3");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_001_the_policies_of_the_runner_count_and_not_those_in_the_store() {
    async fn fails_once(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        match cx.attempt() {
            1 => Err(Failure::temporary("busy")),
            _ => Ok(value),
        }
    }
    let of = |attempts| {
        let retry = Retry::attempts(attempts);
        Begun::new("w").step("a", fails_once).retry(retry).build()
    };
    let client = Client::new(MemoryStore::new());
    // Whoever offered the definition first had others.
    client.start(&of(1), "e", &1).await.unwrap();
    let running = run(runner(&client.store, &Log::default(), &of(2)));
    assert_eq!(wait(&client, &of(2)).await, completed(1));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_002_nothing_changes_if_one_does_not_fit() {
    let one = Begun::new("w").step("a", add).step("b", slowly).build();
    let two = Begun::new("w").step("x", add).step("b", slowly).build();
    let other = Begun::new("other").step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let runner = runner(&client.store, &log, &one);
    let handle = runner.handle();
    let running = run(runner);
    client.start(&one, "e", &1).await.unwrap();
    sleep(seconds(1)).await;
    assert_eq!(handle.replace(&other).await, Err(ReplaceError::Unknown));
    let Err(ReplaceError::Unfit(unfit)) = handle.replace(&two).await else {
        panic!("it was replaced");
    };
    let why = "w e at a: it is done or under way, and the new definition does not have it there";
    assert_eq!(
        unfit.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [why]
    );
    assert_eq!(wait(&client, &one).await, completed(3));
    client.start(&one, "f", &1).await.unwrap();
    assert_eq!(client.wait(&one, "f").await, Ok(completed(3)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_003_a_definition_with_other_steps() {
    let one = Begun::new("w").step("a", slowly).step("b", add).build();
    let two = Begun::new("w")
        .step("a", slowly)
        .step("c", add)
        .step("d", add)
        .build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let runner = runner(&client.store, &log, &one);
    let (handle, local) = (runner.handle(), runner.local());
    let running = run(runner);
    client.start(&one, "e", &1).await.unwrap();
    sleep(seconds(1)).await;
    handle.replace(&two).await.unwrap();
    let since = tokio::time::Instant::now();
    assert_eq!(wait(&client, &two).await, completed(4));
    assert!(since.elapsed() < seconds(10), "{:?}", since.elapsed());
    assert_eq!(said(&log), "begin, end, add 2, add 3");
    assert_eq!(local.run(&one, "f", &1).await, Ok(completed(4)));
    assert_eq!(local.run(&two, "g", &1).await, Ok(completed(4)));
    // And back again.
    handle.replace(&one).await.unwrap();
    client.start(&two, "h", &1).await.unwrap();
    assert_eq!(client.wait(&one, "h").await, Ok(completed(3)));
    running.ends().await;
}

/// The attempt that is under way when it is replaced ends in a way that the new
/// definition has no place for, or that it goes on from in another way.
#[tokio::test(start_paused = true)]
async fn rpl_003_what_an_attempt_under_way_leads_to() {
    async fn refuses(cx: Cx<Log>, _: u32) -> Result<u32, Failure> {
        say(&cx, "begin");
        sleep(seconds(10)).await;
        Err(Failure::refused("no"))
    }
    let lane = |name, step| Begun::new(name).step(step, add).build();
    let chooses = |least: u32, name, step| {
        let is_large = move |value: &u32| *value > least;
        let choice = Choice::when(is_large, lane(name, step)).otherwise(lane("small", "s"));
        Begun::new("w")
            .step("a", slowly)
            .choose("c", choice)
            .build()
    };
    let both = |last: bool| {
        let one = Begun::new("one").step("a", slowly);
        let one = if last { one.step("z", add) } else { one };
        let two = Begun::new("two").step("t", slowly).build();
        let sum = async |_: Cx<Log>, (one, two): (u32, u32)| Ok::<_, Failure>(one + two);
        Begun::new("w")
            .all("both", (one.build(), two))
            .step("sum", sum)
            .build()
    };
    let waits = Begun::new("w").step("a", refuses).or_else("b", slowly);
    let waits = waits
        .wait_for(&STOP, seconds(100))
        .step("c", async |_, (value, _): (u32, Option<Answer<u32>>)| {
            Ok(value)
        });
    let other = Begun::new("w").step("a", refuses).step("d", add).build();
    let longer = Begun::new("w").step("a", slowly).step("b", add).build();
    for (one, two, value, log) in [
        // The choice is that of the new one.
        (
            chooses(1, "large", "l"),
            chooses(5, "huge", "h"),
            3,
            "begin, end, add 2",
        ),
        // It goes on with the old one, also when it waits.
        (waits.build(), other, 2, "begin, begin, end"),
        // What comes after the last step of the old one.
        (
            Begun::new("w").step("a", slowly).build(),
            longer,
            3,
            "begin, end, add 2",
        ),
        // Both lanes are through at once, and the new one has more in one.
        (both(false), both(true), 4, "begin, begin, end, end"),
    ] {
        let client = Client::new(MemoryStore::new());
        let said_there = Log::default();
        let runner = runner(&client.store, &said_there, &one);
        let handle = runner.handle();
        let running = run(runner);
        client.start(&one, "e", &1).await.unwrap();
        sleep(seconds(1)).await;
        handle.replace(&two).await.unwrap();
        assert_eq!(wait(&client, &two).await, completed(value), "{log}");
        assert_eq!(said(&said_there), log);
        running.ends().await;
    }
}

/// Whoever replaces it can stop waiting for that.
#[tokio::test(start_paused = true)]
async fn rpl_002_nobody_waits_for_the_answer() {
    let one = Begun::new("w").step("a", add).build();
    let two = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let runner = runner(&client.store, &Log::default(), &one);
    let handle = runner.handle();
    let mut replaces = Box::pin(handle.replace(&two));
    // It has begun, or is done when it is asked for the first time.
    let is_done = tokio::select! {
        biased;
        _ = &mut replaces => true,
        () = std::future::ready(()) => false,
    };
    drop(replaces);
    let running = run(runner);
    client.start(&one, "e", &1).await.unwrap();
    let value = if is_done { 3 } else { 2 };
    assert_eq!(wait(&client, &one).await, completed(value));
    running.ends().await;
}

/// The process ends, and starts again with the build it has.
#[tokio::test(start_paused = true)]
async fn rpl_006_a_replacement_is_a_deployment() {
    let flow = || {
        let flow = Begun::new("w").step("a", add).sleep("s", seconds(100));
        flow.step("b", add)
    };
    let (one, two) = (flow().build(), flow().step("c", add).build());
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    client.start(&one, "e", &1).await.unwrap();
    let first = runner(&client.store, &log, &one);
    first.handle().replace(&two).await.unwrap();
    let first = run(first);
    sleep(seconds(5)).await;
    first.ends().await;
    let again = run(runner(&client.store, &log, &one));
    sleep(seconds(200)).await;
    assert_eq!(wait(&client, &one).await, held("s", NO_RUNNER));
    client.prefer(&one).await.unwrap();
    sleep(seconds(70)).await;
    assert_eq!(wait(&client, &one).await, completed(3));
    again.ends().await;
}

/// The old name belongs to another step now, and its effect to another key.
#[tokio::test(start_paused = true)]
async fn stp_010_a_name_that_comes_again() {
    async fn takes(cx: Cx<Log>, value: u32) -> Result<u32, Failure> {
        say(&cx, cx.idempotency_key().to_owned());
        Ok(value)
    }
    async fn gives(cx: Cx<Log>, _: u32, _: u32) -> Result<(), Failure> {
        say(&cx, cx.idempotency_key().to_owned());
        Ok(())
    }
    async fn after(_: Cx<Log>, (value, _): (u32, Option<Answer<u32>>)) -> Result<u32, Failure> {
        Ok(value)
    }
    let flow = |version, name| {
        let flow = Begun::new("w").version(version);
        let flow = flow.step(name, takes).undo(gives);
        flow.wait_for(&STOP, seconds(3600)).step("b", after)
    };
    let one = flow("1", "charge").build();
    let two = flow("2", "first").step("charge", takes).undo(gives);
    let two = two.step("no", refuse);
    let two = two.upgrade(Upgrade::from("1").renamed("charge", "first"));
    let two = two.build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &one, &1).await;
    client.signal("e", &STOP, &1).await.unwrap();
    let running = run(runner(&client.store, &log, &two));
    let failed = wait(&client, &two).await;
    assert!(
        matches!(failed, Outcome::Ended(End::Failed { .. })),
        "{failed:?}"
    );
    let said = said(&log);
    let keys: Vec<_> = said.split(", ").filter(|text| text.len() == 32).collect();
    let different: std::collections::BTreeSet<_> = keys.iter().collect();
    assert_eq!((keys.len(), different.len()), (4, 4), "{said}");
    running.ends().await;
}

/// The stream is ahead, but the execution was started without a consumer.
#[tokio::test(start_paused = true)]
async fn upg_013_a_stream_that_was_not_there() {
    async fn items(_: Cx<Log>, value: u32, items: Items<u32>) -> Result<u32, Failure> {
        items.send(value).await?;
        Ok(value)
    }
    async fn after(_: Cx<Log>, (value, _): (u32, Option<Answer<u32>>)) -> Result<u32, Failure> {
        Ok(value)
    }
    let flow = |version| {
        let flow = Begun::new("w").version(version).step("a", add);
        let flow = flow.undo(take_back).wait_for(&STOP, seconds(3600));
        flow.step("b", after)
    };
    let one = flow("1").build();
    let two = flow("2").stream("s", items);
    let two: StreamWorkflow<_, _, _, _> = two.upgrade(Upgrade::from("1")).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    come_to_a_stop(&client, &log, &one, &1).await;
    let flows = Flows::new().with_stream(two);
    let misfits = client.check(&flows).await.unwrap();
    let why = "the new definition has a stream ahead, and nobody would take its items";
    assert_eq!(misfits.unfit[0].to_string(), format!("w e: {why}"));
    let running = run(Runner::new(&client, log.clone(), flows));
    client.signal("e", &STOP, &1).await.unwrap();
    sleep(seconds(70)).await;
    assert_eq!(wait(&client, &one).await, held("stop", why));
    assert_eq!(said(&log), "add 1");
    // It can be cancelled, for which nobody needs a consumer.
    client.cancel("e").await.unwrap();
    sleep(seconds(70)).await;
    let cancelled = wait(&client, &one).await;
    assert!(
        matches!(cancelled, Outcome::Ended(End::Cancelled { .. })),
        "{cancelled:?}"
    );
    assert_eq!(said(&log), "add 1, take back 1");
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_003_replaced_before_the_runner_runs() {
    let one = Begun::new("w").step("a", add).build();
    let two = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    let runner = runner(&client.store, &Log::default(), &one);
    runner.handle().replace(&two).await.unwrap();
    let local = runner.local();
    let running = run(runner);
    assert_eq!(local.run(&one, "e", &1).await, Ok(completed(3)));
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn rpl_004_a_stream_ends_as_it_began() {
    type Streams = StreamWorkflow<Log, u32, u32, u32>;
    async fn items(_: Cx<Log>, count: u32, items: Items<u32>) -> Result<u32, Failure> {
        for item in 0..count {
            sleep(seconds(1)).await;
            items.send(item).await?;
        }
        Ok(count)
    }
    let one: Streams = Begun::new("w")
        .step("a", slowly)
        .stream("s", items)
        .step("b", add)
        .build();
    let two: Streams = Begun::new("w")
        .step("a", slowly)
        .stream("s", items)
        .step("c", refuse)
        .build();
    // Before the stream, whose consumer is there already, and in the middle.
    for before in [1, 12] {
        let client = Client::new(MemoryStore::new());
        let log = Log::default();
        let flows = Flows::new().with_stream(one.clone());
        let runner = Runner::new(&client, log.clone(), flows);
        let (handle, local) = (runner.handle(), runner.local());
        let running = run(runner);
        let mut open = local.open(&one, "e", &4).await.unwrap();
        sleep(seconds(before)).await;
        handle.replace_stream(&two).await.unwrap();
        let mut count = 0;
        while open.next().await.is_some() {
            count += 1;
        }
        assert_eq!(count, 5);
        let again = local.open(&one, "f", &1).await;
        assert_eq!(again.err(), Some(StartError::Replaced));
        // What follows the items has the new definition.
        let failed = open.outcome().await.unwrap();
        assert!(
            matches!(failed, Outcome::Ended(End::Failed { .. })),
            "{failed:?}"
        );
        running.ends().await;
    }
}

#[tokio::test(start_paused = true)]
async fn rpl_005_more_and_fewer_at_the_same_time() {
    let workflow = Begun::new("w").step("a", slowly).build();
    let client = Client::new(MemoryStore::new());
    let log = Log::default();
    let runner = runner(&client.store, &log, &workflow).concurrency(1);
    let handle = runner.handle();
    let running = run(runner);
    for id in 0..6 {
        client
            .start(&workflow, &format!("e{id}"), &1)
            .await
            .unwrap();
    }
    let begun = || said(&log).matches("begin").count();
    sleep(seconds(1)).await;
    assert_eq!(begun(), 1);
    handle.concurrency(4);
    sleep(Duration::from_millis(1)).await;
    assert_eq!(begun(), 4);
    handle.concurrency(1);
    sleep(seconds(18)).await;
    assert_eq!(begun(), 5);
    running.ends().await;
}

#[tokio::test(start_paused = true)]
async fn mod_004_a_store_that_is_stopped_is_not_taken_over() {
    let one = Begun::new("w").step("a", add).build();
    let two = Begun::new("w").step("a", add).step("b", add).build();
    let client = Client::new(MemoryStore::new());
    client.start(&one, "e", &1).await.unwrap();
    client.set_mode(Mode::Stopped, "a backup").await.unwrap();
    let running = run(runner(&client.store, &Log::default(), &two));
    sleep(seconds(300)).await;
    assert_eq!(load(&client.store, "e").await.revision, 1);
    client.set_mode(Mode::Open, "I looked").await.unwrap();
    assert_eq!(wait(&client, &two).await, completed(3));
    running.ends().await;
}
