//! Every decision is made, and has to lead to where the explanation says.

use super::Offer;
use crate::caller::Caller;
use crate::client::Client;
use crate::flow::{Refusal, Workflow};
use crate::machine::view::Phase;
use crate::operate::tests::{Begun, add, refuse, who_knows};
use crate::operate::{Acted, Action, Decision};
use crate::runner::{Flows, Runner};
use crate::signal::Signal;
use crate::step::{Cx, Data, Failure};
use crate::store::MemoryStore;
use std::future::pending;
use std::sync::atomic::AtomicU32;
use std::time::Duration;
use tokio::time::sleep;

const GO: Signal<u32> = Signal::new("go");
const HOUR: Duration = Duration::from_secs(3600);

type Either = (u32, Result<u32, Refusal>);

async fn fine(_: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
    Ok(())
}

async fn unsure(cx: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
    who_knows(cx, 0).await.map(drop)
}

async fn take<T: Send>(_: Cx<AtomicU32>, _: T) -> Result<u32, Failure> {
    Ok(1)
}

#[derive(Clone, Copy)]
enum Before {
    Nothing,
    Cancel,
    Pause,
}

/// What the runner does after the decision, until it begins with a step.
struct Then {
    undoes: Vec<String>,
    /// What it begins with.
    first: Option<String>,
    state: Phase,
    step: Option<String>,
}

async fn decide(client: &Client<MemoryStore>, offer: &Offer, revision: u64) -> Then {
    let settle = Action::Settle {
        step: offer.step.clone().unwrap(),
        decision: match offer.action {
            "happened" => Decision::Happened(7.into()),
            "did_not_happen" => Decision::DidNotHappen,
            _ => Decision::RunAgain,
        },
    };
    let kim = client.by(Caller::new("kim"));
    let acted = kim.act("e", revision, settle, "I looked").await;
    if let Acted::Proposed { revision } = acted.unwrap() {
        let lee = client.by(Caller::new("lee"));
        lee.act("e", revision, Action::Approve, "").await.unwrap();
    }
    sleep(Duration::from_secs(2)).await;
    let mut events = client.history("e").await.unwrap();
    let settled = events.iter().rposition(|event| event.what == "settled");
    let mut undoes = Vec::new();
    let mut first = None;
    for event in events.drain(settled.unwrap() + 1..) {
        match event.what.as_str() {
            "undo_succeeded" => undoes.extend(event.step),
            "began" | "told_child" => {
                first = event.step;
                break;
            }
            _ => {}
        }
    }
    let now = client.explain("e").await.unwrap().summary;
    Then {
        undoes,
        first,
        state: now.state,
        step: now.step,
    }
}

/// How many decisions there were.
async fn compare<O: Data>(
    workflow: Workflow<AtomicU32, u32, O>,
    others: Flows<AtomicU32>,
    before: Before,
) -> usize {
    for index in 0.. {
        let client = Client::new(MemoryStore::new());
        let flows = others.clone().with(workflow.clone());
        let runner = Runner::new(&client, AtomicU32::new(0), flows);
        let running = tokio::spawn(runner.run(pending()));
        client.start(&workflow, "e", &1).await.unwrap();
        sleep(Duration::from_secs(2)).await;
        match before {
            Before::Nothing => {}
            Before::Cancel => client.cancel("e").await.unwrap(),
            Before::Pause => client.pause("e").await.unwrap(),
        }
        sleep(Duration::from_secs(2)).await;
        let explained = client.explain("e").await.unwrap();
        let offers = explained.offers.iter();
        let mut offers = offers.filter(|offer| offer.leads_to.is_some());
        let Some(offer) = offers.nth(index) else {
            return index;
        };
        let expected = offer.leads_to.as_ref().unwrap();
        let then = decide(&client, offer, explained.summary.revision).await;
        let what = format!(
            "{} {}: {expected:?}, not {:?} {:?} {:?} {:?}",
            offer.action,
            offer.step.as_deref().unwrap(),
            then.state,
            then.step,
            then.undoes,
            then.first,
        );
        assert_eq!(then.undoes, expected.undoes, "{what}");
        if expected.state.has_ended() {
            assert_eq!(then.state, expected.state, "{what}");
        } else if let Some(first) = then.first {
            assert_eq!(Some(first), expected.step, "{what}");
        } else {
            let now = (then.state, then.step);
            assert_eq!(now, (expected.state, expected.step.clone()), "{what}");
        }
        running.abort();
    }
    unreachable!()
}

#[tokio::test(start_paused = true)]
async fn ops_016_beside_a_lane_that_waits() {
    let unknown = || Begun::new("x").step("a", who_knows).build();
    let start = || Begun::new("w").step("s", add).undo(fine);
    let signal = Begun::new("y").wait_for(&GO, HOUR).build();
    let signal = start().all("l", (unknown(), signal)).step("z", take);
    let time = Begun::new("y").sleep("night", HOUR);
    let time = time.step("q", add).undo(fine).build();
    let time = start().all("l", (unknown(), time)).step("z", take);
    let child = Begun::new("c").step("b", add).undo(fine);
    let child = child.wait_for(&GO, HOUR).build();
    let waits = Begun::new("y").child("k", &child).build();
    let waits = start().all("l", (unknown(), waits)).step("z", take);
    let mut count = 0;
    let (none, with) = (Flows::new, Flows::new().with(child));
    count += compare(signal.build(), none(), Before::Nothing).await;
    count += compare(time.build(), none(), Before::Nothing).await;
    count += compare(waits.build(), with, Before::Nothing).await;
    assert_eq!(count, 9);
}

#[tokio::test(start_paused = true)]
async fn ops_016_with_all_that_can_follow_a_refusal() {
    let start = || Begun::new("w").step("s", add).undo(fine);
    let held = |name| Begun::new(name).step("a", who_knows);
    let done = |name| Begun::new(name).step("c", add).undo(fine);
    let mut count = 0;
    let none = Flows::new;

    let lanes = (
        held("x").step("b", add).undo(fine).build(),
        done("y").step("d", refuse).build().optional(),
    );
    let beside_an_optional = start().all("l", lanes).step("z", take::<Either>);
    count += compare(beside_an_optional.build(), none(), Before::Nothing).await;
    let lanes = (
        held("x").step("b", add).undo(fine).build(),
        done("y").step("d", refuse).build(),
    );
    let beside_a_refused = start().all("l", lanes).step("z", take::<(u32, u32)>);
    count += compare(beside_a_refused.build(), none(), Before::Nothing).await;
    let lanes = (
        done("x").build(),
        done("y").step("a", who_knows).build().optional(),
    );
    let in_an_optional = start().all("l", lanes).step("z", take::<Either>);
    count += compare(in_an_optional.build(), none(), Before::Nothing).await;
    let lanes = (
        done("x").build(),
        done("y")
            .step("a", refuse)
            .hold_on_refusal()
            .build()
            .optional(),
    );
    let refused_in_an_optional = start().all("l", lanes).step("z", take::<Either>);
    count += compare(refused_in_an_optional.build(), none(), Before::Nothing).await;

    let instead = start().step("a", who_knows).or_else("i", add);
    let instead = instead.step("t", add).undo(fine);
    count += compare(instead.build(), none(), Before::Nothing).await;
    let refused = start().step("a", refuse).hold_on_refusal().step("t", add);
    count += compare(refused.build(), none(), Before::Nothing).await;
    let refused = start().step("a", refuse).or_else("i", refuse);
    let refused = refused.hold_on_refusal().step("t", add);
    count += compare(refused.build(), none(), Before::Nothing).await;
    let undo = Begun::new("w").step("s", add).undo(unsure);
    let undo = undo.step("t", add).undo(fine).step("r", refuse);
    count += compare(undo.build(), none(), Before::Nothing).await;
    let unknown = start().step("a", who_knows).step("t", add).build();
    count += compare(unknown.clone(), none(), Before::Cancel).await;
    count += compare(unknown, none(), Before::Pause).await;
    assert_eq!(count, 27);
}
