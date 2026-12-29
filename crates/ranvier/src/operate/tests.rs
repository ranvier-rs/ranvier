//! The rules of `docs/spec/operate.md`.

use super::{ActError, Acted, Action, Decision, Offer};
use crate::caller::Caller;
use crate::client::{Client, End, Outcome};
use crate::flow::{Flow, StreamWorkflow, Workflow, node};
use crate::machine::record::Record;
use crate::runner::{Flows, Runner};
use crate::signal::{Answer, Signal};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{MemoryStore, StoreError};
use crate::stream::Items;
use std::future::pending;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

type Begun = Flow<AtomicU32, u32, u32, u32, node::Start>;
type Whole = Workflow<AtomicU32, u32, u32>;

/// The first time nobody knows whether it happened.
async fn who_knows(cx: Cx<AtomicU32>, value: u32) -> Result<u32, Failure> {
    match cx.fetch_add(1, Ordering::SeqCst) {
        0 => Err(Failure::unknown("no answer")),
        _ => Ok(value + 1),
    }
}

async fn refuse(_: Cx<AtomicU32>, _: u32) -> Result<u32, Failure> {
    Err(Failure::refused("no"))
}

async fn undo(cx: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
    who_knows(cx, 0).await.map(drop)
}

async fn add(_: Cx<AtomicU32>, value: u32) -> Result<u32, Failure> {
    Ok(value + 1)
}

/// People who look at the execution `e` of a workflow that waits for them.
struct Desk {
    kim: Client<MemoryStore>,
    lee: Client<MemoryStore>,
    workflow: Whole,
}

impl Desk {
    async fn new(workflow: Whole) -> Self {
        let client = Client::new(MemoryStore::new());
        let flows = Flows::new().with(workflow.clone());
        let runner = Runner::new(&client, AtomicU32::new(0), flows);
        tokio::spawn(runner.run(pending()));
        client.start(&workflow, "e", &1).await.unwrap();
        let desk = Self {
            kim: client.by(Caller::new("kim")),
            lee: client.by(Caller::new("lee")),
            workflow,
        };
        assert!(matches!(desk.outcome().await, Outcome::Held(_)));
        desk
    }

    async fn outcome(&self) -> Outcome<u32> {
        self.kim.wait(&self.workflow, "e").await.unwrap()
    }

    async fn revision(&self) -> u64 {
        self.kim.explain("e").await.unwrap().summary.revision
    }

    async fn settles(
        &self,
        who: &Client<MemoryStore>,
        decision: Decision,
    ) -> Result<Acted, ActError> {
        let step = "a".to_owned();
        let action = Action::Settle { step, decision };
        who.act("e", self.revision().await, action, "I looked")
            .await
    }

    async fn approves(&self, who: &Client<MemoryStore>) -> Result<Acted, ActError> {
        let revision = self.revision().await;
        who.act("e", revision, Action::Approve, "").await
    }
}

fn once() -> Whole {
    Begun::new("w").step("a", who_knows).build()
}

#[tokio::test(start_paused = true)]
async fn ops_001_a_decision_is_about_what_was_seen() {
    let desk = Desk::new(once()).await;
    let seen = desk.revision().await;
    let again = || Action::Settle {
        step: "a".into(),
        decision: Decision::RunAgain,
    };
    desk.kim.pause("e").await.unwrap();
    let stale = desk.kim.act("e", seen, again(), "I looked").await;
    let revision = seen + 1;
    assert_eq!(stale, Err(ActError::Stale { revision }));
    assert_eq!(desk.revision().await, revision);
    let missing = desk.kim.act("x", 1, again(), "I looked").await;
    assert_eq!(missing, Err(ActError::Store(StoreError::NotFound)));

    // Two people at the same moment.
    let both = [&desk.kim, &desk.lee].map(|who| who.act("e", revision, again(), "I looked"));
    let [first, second] = both;
    let revision = revision + 1;
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first, Ok(Acted::Proposed { revision }));
    assert_eq!(second, Err(ActError::Stale { revision }));
}

#[tokio::test(start_paused = true)]
async fn ops_002_a_second_person_agrees() {
    let undone = Begun::new("w")
        .step("b", add)
        .undo(undo)
        .step("c", refuse)
        .build();
    for (decision, end) in [
        (
            Decision::Happened(7.into()),
            Outcome::Ended(End::Completed(7)),
        ),
        (Decision::RunAgain, Outcome::Ended(End::Completed(2))),
    ] {
        let desk = Desk::new(once()).await;
        let before = desk.outcome().await;
        let revision = desk.revision().await + 1;
        let proposed = desk.settles(&desk.kim, decision.clone()).await;
        assert_eq!(proposed, Ok(Acted::Proposed { revision }));
        assert_eq!(desk.outcome().await, before, "nothing happens yet");
        let proposal = desk.kim.explain("e").await.unwrap().proposal.unwrap();
        let step = "a".to_owned();
        assert_eq!(proposal.action, Action::Settle { step, decision });
        assert_eq!(
            (proposal.by.subject.as_str(), proposal.reason.as_str()),
            ("kim", "I looked")
        );
        let revision = revision + 1;
        let applied = desk.approves(&desk.lee).await;
        assert_eq!(applied, Ok(Acted::Applied { revision }));
        assert_eq!(desk.outcome().await, end);
        let records = desk.kim.store.load(None, "e").await.unwrap().unwrap();
        let is_there = |record: &Record| match record {
            Record::Settled {
                by, approved_by, ..
            } => by.subject == "kim" && approved_by.as_ref().is_some_and(|by| by.subject == "lee"),
            _ => false,
        };
        assert!(records.records.iter().any(is_there));
    }

    // What may happen twice needs nobody else, for a step and for an undo.
    let repeatable = Begun::new("w").step("a", who_knows).repeatable().build();
    let desk = Desk::new(repeatable).await;
    let happened = desk.settles(&desk.kim, Decision::DidNotHappen).await;
    assert!(matches!(happened, Ok(Acted::Proposed { .. })));
    let again = desk.settles(&desk.kim, Decision::RunAgain).await;
    assert!(matches!(again, Ok(Acted::Applied { .. })));
    assert_eq!(desk.outcome().await, Outcome::Ended(End::Completed(2)));
    let desk = Desk::new(undone).await;
    let action = |decision| Action::Settle {
        step: "b".into(),
        decision,
    };
    let revision = desk.revision().await;
    let again = action(Decision::RunAgain);
    let again = desk.kim.act("e", revision, again, "I looked").await;
    assert!(matches!(again, Ok(Acted::Proposed { .. })));
    let undone = Begun::new("w")
        .step("b", add)
        .undo_repeatable(undo)
        .step("c", refuse)
        .build();
    let desk = Desk::new(undone).await;
    let revision = desk.revision().await;
    let again = action(Decision::RunAgain);
    let again = desk.kim.act("e", revision, again, "I looked").await;
    assert!(matches!(again, Ok(Acted::Applied { .. })));
    assert!(matches!(
        desk.outcome().await,
        Outcome::Ended(End::Failed { .. })
    ));
}

#[tokio::test(start_paused = true)]
async fn ops_003_nobody_agrees_with_themselves() {
    let desk = Desk::new(once()).await;
    let nothing = desk.approves(&desk.lee).await;
    let why = "nothing waits for approval".to_owned();
    assert_eq!(nothing, Err(ActError::NotApplicable(why)));
    let proposed = desk.settles(&desk.kim, Decision::RunAgain).await;
    assert!(proposed.is_ok());
    let itself = desk.approves(&desk.kim).await;
    assert_eq!(itself, Err(ActError::Forbidden));
    let mut tool = Caller::new("bot");
    tool.agent = true;
    let tool = desk.kim.by(tool);
    assert_eq!(desk.approves(&tool).await, Err(ActError::Forbidden));
    let mut stranger = Caller::new("lee");
    stranger.tenant = Some("other".into());
    let stranger = desk.kim.by(stranger);
    let not_there = Err(ActError::Store(StoreError::NotFound));
    assert_eq!(
        stranger.act("e", 1, Action::Approve, "").await.map(drop),
        not_there
    );

    // A tool only proposes, even what needs no approval.
    let repeatable = Begun::new("w").step("a", who_knows).repeatable().build();
    let desk = Desk::new(repeatable).await;
    let proposed = desk.settles(&tool_at(&desk), Decision::RunAgain).await;
    assert!(matches!(proposed, Ok(Acted::Proposed { .. })));
    let applied = desk.approves(&desk.kim).await;
    assert!(matches!(applied, Ok(Acted::Applied { .. })));
}

fn tool_at(desk: &Desk) -> Client<MemoryStore> {
    let mut tool = Caller::new("bot");
    tool.agent = true;
    desk.kim.by(tool)
}

#[tokio::test(start_paused = true)]
async fn ops_004_a_proposal_is_about_what_was_seen_too() {
    let desk = Desk::new(once()).await;
    desk.settles(&desk.kim, Decision::RunAgain).await.unwrap();
    let proposed = desk.revision().await;
    desk.kim.cancel("e").await.unwrap();
    let stale = desk.lee.act("e", proposed, Action::Approve, "").await;
    assert!(matches!(stale, Err(ActError::Stale { .. })));
    let void = desk.approves(&desk.lee).await;
    assert!(matches!(void, Err(ActError::NotApplicable(_))));
    assert_eq!(desk.kim.explain("e").await.unwrap().proposal, None);
}

#[tokio::test(start_paused = true)]
async fn ops_005_what_can_be_decided() {
    let desk = Desk::new(once()).await;
    let explained = desk.kim.explain("e").await.unwrap();
    let summary = &explained.summary;
    let texts = [
        &summary.id,
        &summary.workflow,
        &summary.state,
        summary.step.as_ref().unwrap(),
        summary.reason.as_ref().unwrap(),
        &summary.caller.subject,
    ];
    let expected = ["e", "w", "held", "a", "no answer", "ranvier:system"];
    assert_eq!(texts, expected);
    // The key is random: see below.
    let given = |mut offers: Vec<Offer>| {
        for offer in &mut offers {
            offer.idempotency_key = None;
        }
        offers
    };
    let offer = |decision, needs_approval| Offer {
        step: "a".into(),
        reason: "no answer".into(),
        decision,
        undo: false,
        idempotency_key: None,
        needs_approval,
    };
    let all = |again| {
        vec![
            offer("happened", true),
            offer("did_not_happen", true),
            offer("run_again", again),
        ]
    };
    assert_eq!(given(explained.offers), all(true));
    let repeatable = Begun::new("w").step("a", who_knows).repeatable().build();
    let desk = Desk::new(repeatable).await;
    let offers = desk.kim.explain("e").await.unwrap().offers;
    assert_eq!(given(offers), all(false));
    desk.settles(&desk.kim, Decision::RunAgain).await.unwrap();
    desk.outcome().await;
    let ended = desk.kim.explain("e").await.unwrap();
    assert_eq!(
        (ended.summary.state.as_str(), ended.offers.len()),
        ("completed", 0)
    );
}

#[tokio::test(start_paused = true)]
async fn ops_005_the_key_that_was_given_away() {
    async fn step(cx: Cx<AtomicU32>, _: u32) -> Result<u32, Failure> {
        Err(Failure::unknown(cx.idempotency_key()))
    }
    async fn undo(cx: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
        Err(Failure::unknown(cx.idempotency_key()))
    }
    for (workflow, of_undo) in [
        (
            Begun::new("w").step("b", add).step("a", step).build(),
            false,
        ),
        (
            Begun::new("w")
                .step("a", add)
                .undo(undo)
                .step("b", refuse)
                .build(),
            true,
        ),
    ] {
        let desk = Desk::new(workflow).await;
        let offers = desk.kim.explain("e").await.unwrap().offers;
        assert_eq!(offers.len(), 3);
        for offer in offers {
            assert_eq!((offer.step.as_str(), offer.undo), ("a", of_undo));
            assert_eq!(offer.idempotency_key, Some(offer.reason));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn ops_005_what_is_waited_for() {
    const GO: Signal<u32> = Signal::new("go");
    let minute = Duration::from_secs(60);
    async fn first(_: Cx<AtomicU32>, lanes: (Waits, u32, u32)) -> Result<u32, Failure> {
        Ok(lanes.1)
    }
    type Waits = (u32, Option<Answer<u32>>);
    let child = Begun::new("child").step("a", who_knows).build();
    let lanes = (
        Begun::new("x").wait_for(&GO, minute).build(),
        Begun::new("y").sleep("night", 2 * minute).build(),
        Begun::new("z").child("other", &child).build(),
    );
    let workflow = Begun::new("w").all("l", lanes).step("a", first).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(workflow.clone()).with(child.clone());
    let runner = Runner::new(&client, AtomicU32::new(0), flows);
    tokio::spawn(runner.run(pending()));
    client.start(&workflow, "e", &1).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let explained = client.explain("e").await.unwrap();
    assert_eq!(explained.summary.state, "waiting");
    let [signal, time, execution] = &explained.awaited[..] else {
        panic!("{:?}", explained.awaited)
    };
    assert_eq!((signal.step.as_str(), signal.what), ("l/x/go", "signal"));
    assert_eq!((time.step.as_str(), time.what), ("l/y/night", "time"));
    assert_eq!(time.until.unwrap() - signal.until.unwrap(), 60_000);
    assert_eq!(
        (execution.step.as_str(), execution.what, execution.until),
        ("l/z/other", "execution", None)
    );
    // Why it does not go on is in the other one.
    let id = execution.execution.as_ref().unwrap();
    let other = client.explain(id).await.unwrap();
    assert_eq!(other.summary.reason.as_deref(), Some("no answer"));
    client.settle(id, "a", Decision::RunAgain).await.unwrap();
    client.wait(&workflow, "e").await.unwrap();
    let ended = client.explain("e").await.unwrap();
    assert!(ended.awaited.is_empty());
}

#[tokio::test(start_paused = true)]
async fn ops_006_a_decision_that_cannot_be() {
    let desk = Desk::new(once()).await;
    let revision = desk.revision().await;
    let settle = async |step: &str, decision, reason: &str| {
        let step = step.to_owned();
        let action = Action::Settle { step, decision };
        match desk.kim.act("e", revision, action, reason).await {
            Err(ActError::NotApplicable(why)) => why,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        settle("a", Decision::RunAgain, " ").await,
        "a decision needs a reason"
    );
    let not_there = settle("b", Decision::RunAgain, "why").await;
    assert_eq!(not_there, "the step does not wait for a decision");
    let large = Decision::Happened("x".repeat(100_000_000).into());
    assert_eq!(settle("a", large, "why").await, "the value is too large");
    assert_eq!(desk.revision().await, revision);
}

#[tokio::test(start_paused = true)]
async fn ops_007_a_stream_cannot_be_paused() {
    async fn wait(cx: Cx<AtomicU32>, _: u32, _: Items<u32>) -> Result<u32, Failure> {
        cx.stop_requested().await;
        Err(Failure::Interrupted)
    }
    let workflow: StreamWorkflow<_, _, _, _> = Begun::new("w").stream("s", wait).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with_stream(workflow.clone());
    let runner = Runner::new(&client, AtomicU32::new(0), flows);
    let local = runner.local();
    tokio::spawn(runner.run(pending()));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let stream = local.open(&workflow, "e", &1).await.unwrap();
    let paused = client.pause("e").await;
    assert!(matches!(paused, Err(ActError::NotApplicable(_))));
    client.cancel("e").await.unwrap();
    let outcome = stream.outcome().await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Cancelled { .. })));
}
