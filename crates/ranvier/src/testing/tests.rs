//! The rules of `docs/spec/testing.md`, and what a store that is not one of the
//! library's does with the rules of the others.

use super::rival::{Flaw, Rival, rival};
use super::{Crashes, Fault, to_the_end};
use crate::client::{Client, End, Outcome};
use crate::flow::{Flow, Workflow, node};
use crate::look::{Filter, Offer};
use crate::machine::plan::Retry;
use crate::machine::view::Phase;
use crate::operate::Decision;
use crate::runner::deaths::{World, cases, one_fault};
use crate::runner::secrets::{a_store_that_wants_keys, a_whole_execution, ring};
use crate::runner::{Flows, Runner, alerts, owners, times};
use crate::step::{Cx, Failure};
use crate::store::{MemoryStore, ShelfStore, Store};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// What the bank has, by the key of each payment.
type Bank = Arc<Mutex<Vec<String>>>;
type Begun = Flow<Bank, u32, u32, u32, node::Start>;
type Whole = Workflow<Bank, u32, u32>;

async fn pay(cx: Cx<Bank>, value: u32) -> Result<u32, Failure> {
    let key = cx.idempotency_key().to_owned();
    cx.lock().unwrap().push(key);
    Ok(value + 1)
}

async fn wait(cx: Cx<Bank>, value: u32) -> Result<u32, Failure> {
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop(cx);
    Ok(value)
}

/// Pays in every place there is, and gives what was printed for each crash and
/// what the bank has.
async fn crashes<S: Store>(
    open: impl AsyncFn() -> S,
    workflow: &Whole,
    flows: impl Fn() -> Flows<Bank>,
) -> Vec<(String, usize, usize)> {
    let mut seen = Vec::new();
    for mut crash in Crashes::new() {
        let bank = Bank::default();
        let client = Client::new(open().await);
        let mut asked = 0;
        // Whoever decides asks the bank about the key.
        let decide = |offer: &Offer| {
            asked += 1;
            let key = offer.idempotency_key.as_ref().unwrap();
            match bank.lock().unwrap().contains(key) {
                true => Decision::Happened(2.into()),
                false => Decision::RunAgain,
            }
        };
        let runner = |client: &Client<_>| Runner::new(client, bank.clone(), flows());
        let end = crash.run(&client, runner, async {
            client.start(workflow, "e", &1).await.unwrap();
            to_the_end(&client, workflow, "e", decide).await.unwrap()
        });
        assert_eq!(end.await, End::Completed(2), "{crash}");
        let paid = bank.lock().unwrap().len();
        seen.push((crash.to_string(), paid, asked));
    }
    seen
}

#[tokio::test(start_paused = true)]
async fn tst_001_a_crash_before_and_after_every_write() {
    every_place(async || MemoryStore::new()).await;
}

pub(crate) async fn every_place<S: Store>(open: impl AsyncFn() -> S) {
    let workflow = Begun::new("w").step("a", pay).step("b", wait).build();
    let flows = || Flows::new().with(workflow.clone());
    let seen = crashes(open, &workflow, flows).await;
    let expected = [
        ("no crash", 1, 0),
        ("a crash before it wrote: began a in e", 1, 0),
        ("a crash after it wrote: began a in e", 1, 1),
        ("a crash before it wrote: succeeded a, began b in e", 1, 1),
        ("a crash after it wrote: succeeded a, began b in e", 1, 1),
        ("a crash before it wrote: succeeded b, ended in e", 1, 1),
        ("a crash after it wrote: succeeded b, ended in e", 1, 0),
        // There is no other write. Whoever looks for it sees nothing go wrong.
        ("a crash before write 4 that never came", 1, 0),
    ];
    let expected = expected.map(|(text, paid, asked)| (text.to_owned(), paid, asked));
    assert_eq!(seen, expected);
}

#[tokio::test(start_paused = true)]
async fn tst_001_a_step_that_says_it_can_be_repeated() {
    // It cannot, and that is what is to be found.
    let workflow = Begun::new("w").step("a", pay).repeatable().build();
    let flows = || Flows::new().with(workflow.clone());
    let seen = crashes(async || MemoryStore::new(), &workflow, flows).await;
    let twice = seen.iter().filter(|(_, paid, _)| *paid > 1).count();
    assert_eq!(twice, 1, "{seen:?}");
    assert!(seen.iter().all(|(_, _, asked)| *asked == 0));
}

#[tokio::test(start_paused = true)]
async fn tst_002_whoever_waits_in_another_execution() {
    let child = Begun::new("child").step("a", pay).build();
    let workflow = Begun::new("w").child("c", &child).build();
    let flows = || Flows::new().with(workflow.clone()).with(child.clone());
    let seen = crashes(async || MemoryStore::new(), &workflow, flows).await;
    assert!(seen.iter().any(|(_, _, asked)| *asked == 1));
    assert!(seen.iter().all(|(_, paid, _)| *paid == 1), "{seen:?}");
}

/// With a clock that does not stand still.
#[tokio::test]
async fn tst_003_days_are_over_at_once() {
    let day = Duration::from_secs(24 * 3600);
    async fn later(cx: Cx<Bank>, value: u32) -> Result<u32, Failure> {
        match cx.attempt() {
            1 => Err(Failure::temporary("tomorrow")),
            _ => pay(cx, value).await,
        }
    }
    let child = Begun::new("child").sleep("t", day).build();
    let workflow = Begun::new("w")
        .sleep("s", 30 * day)
        .step("a", later)
        .retry(Retry::attempts(2).every(day))
        .child("c", &child)
        .build();
    let begin = 1_800_000_000_000;
    let client = Client::new(MemoryStore::new().at(begin));
    let flows = Flows::new().with(workflow.clone()).with(child);
    tokio::spawn(Runner::new(&client, Bank::default(), flows).run(std::future::pending()));
    client.start(&workflow, "e", &1).await.unwrap();
    let nobody = |offer: &Offer| panic!("{offer:?}");
    let end = to_the_end(&client, &workflow, "e", nobody).await.unwrap();
    assert_eq!(end, End::Completed(2));
    let summary = client.explain("e").await.unwrap().summary;
    assert_eq!(summary.started_at, begin);
    let took = summary.ended_at.unwrap() - begin;
    assert!(
        (took - 32 * day.as_millis() as i64).abs() < 10_000,
        "{took}"
    );
}

/// Nobody skips the time in which somebody works, or what is due before.
#[tokio::test(start_paused = true)]
async fn tst_003_one_waits_longer_than_another() {
    let day = Duration::from_secs(24 * 3600);
    let child = Begun::new("child").step("b", wait).sleep("t", day).build();
    let workflow = Begun::new("w").all(
        "l",
        (
            Begun::new("x").sleep("s", 2 * day).build(),
            Begun::new("y").child("c", &child).build(),
        ),
    );
    let workflow = workflow.build();
    for mut crash in Crashes::new() {
        let client = Client::new(MemoryStore::new());
        let runner = |client: &Client<_>| {
            let flows = Flows::new().with(workflow.clone()).with(child.clone());
            Runner::new(client, Bank::default(), flows)
        };
        let scenario = async {
            client.start(&workflow, "e", &1).await.unwrap();
            let again = |_: &Offer| Decision::RunAgain;
            to_the_end(&client, &workflow, "e", again).await.unwrap()
        };
        let end = crash.run(&client, runner, scenario).await;
        assert_eq!(end, End::Completed((1, 1)));
        for (of, days) in [("child", 1), ("w", 2)] {
            let filter = Filter {
                workflow: Some(of.to_owned()),
                ..Filter::default()
            };
            let found = client.list(&filter).await.unwrap().executions.remove(0);
            let took = found.ended_at.unwrap() - found.started_at;
            let more = took - days * day.as_millis() as i64;
            // Whoever dies is missed at once, too, and not in half a minute.
            assert!((0..10_000).contains(&more), "{of} {more}: {crash}");
        }
    }
}

#[tokio::test]
async fn tst_003_a_test_that_moves_the_clock_itself() {
    let day = Duration::from_secs(24 * 3600);
    let store = MemoryStore::new();
    let workflow = Begun::new("w").sleep("s", day).step("a", pay).build();
    let client = Client::new(store.clone());
    let flows = Flows::new().with(workflow.clone());
    tokio::spawn(Runner::new(&client, Bank::default(), flows).run(std::future::pending()));
    client.start(&workflow, "e", &1).await.unwrap();
    while client.explain("e").await.unwrap().awaited.is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    store.skip(day / 2);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let waits = client.explain("e").await.unwrap().summary.state;
    assert_eq!(waits, Phase::Waiting);
    store.skip(day / 2);
    let end = client.wait(&workflow, "e").await.unwrap();
    assert_eq!(end, Outcome::Ended(End::Completed(2)));
}

#[test]
#[should_panic(expected = "call its `run`")]
fn tst_001_a_crash_that_is_not_used() {
    for crash in Crashes::new() {
        assert_eq!(crash.fate.fault, Fault::DieBefore);
    }
}

#[tokio::test(start_paused = true)]
async fn run_001_another_store_and_a_fault_at_every_moment() {
    let mut plays = 0;
    for case in cases() {
        plays += one_fault(&rival(), World::default, &case).await;
    }
    assert!(plays > 200, "only {plays}");
}

#[tokio::test(start_paused = true)]
async fn sto_012_the_other_rules_in_another_store() {
    let store = rival().codec(ring("one"));
    let written = a_whole_execution(&store).await;
    assert!(!written.contains("secret"), "{written}");
    let plain = rival();
    let coded = plain.clone().codec(ring("one"));
    a_store_that_wants_keys(&plain, &coded).await;
    alerts::a_failure_and_what_waits(&rival()).await;
    alerts::what_was_before(&rival()).await;
    times::a_start_that_comes_too_late(&rival()).await;
    let store = rival();
    owners::what_is_deleted(&store, 5, async || store.count().await).await;
}

/// It says that it failed, and has written it. Nobody pays twice.
#[tokio::test(start_paused = true)]
async fn sto_013_a_commit_of_which_nobody_knows() {
    let workflow = Begun::new("w").step("a", pay).step("b", wait).build();
    for before in 0..3 {
        let store = ShelfStore::with_clock(Rival::with(Flaw::Unsure), Some(Instant::now()));
        let client = Client::new(store);
        for id in 0..before {
            _ = client.start(&workflow, &format!("x{id}"), &1).await;
        }
        let bank = Bank::default();
        // A runner ends if it cannot begin, and somebody starts the program again.
        let (its, whole, account) = (client.clone(), workflow.clone(), bank.clone());
        tokio::spawn(async move {
            loop {
                let flows = Flows::new().with(whole.clone());
                let runner = Runner::new(&its, account.clone(), flows);
                _ = runner.run(std::future::pending()).await;
            }
        });
        while client.start(&workflow, "e", &1).await.is_err() {}
        let decide = |offer: &Offer| {
            let key = offer.idempotency_key.as_ref().unwrap();
            match bank.lock().unwrap().contains(key) {
                true => Decision::Happened(2.into()),
                false => Decision::RunAgain,
            }
        };
        let end = to_the_end(&client, &workflow, "e", decide).await.unwrap();
        assert_eq!(end, End::Completed(2), "{before}");
        let paid = bank.lock().unwrap().clone();
        let once: std::collections::BTreeSet<_> = paid.iter().collect();
        assert_eq!(once.len(), paid.len(), "{before}: {paid:?}");
    }
}
