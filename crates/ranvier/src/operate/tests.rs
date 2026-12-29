//! The rules of `docs/spec/operate.md`.

use super::{ActError, Acted, Action, Decision};
use crate::caller::Caller;
use crate::client::{Client, End, Held, Outcome, StartError};
use crate::flow::{Flow, StreamWorkflow, Workflow, node};
use crate::json::Json;
use crate::machine::record::Record;
use crate::machine::view::Phase;
use crate::mode::Mode;
use crate::runner::{Flows, Runner};
use crate::step::{Cx, Failure};
use crate::store::backend::Backend;
use crate::store::{MemoryStore, Store, StoreError};
use crate::stream::Items;
use std::future::pending;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::time::sleep;
use uuid::Uuid;

pub(crate) type Begun = Flow<AtomicU32, u32, u32, u32, node::Start>;
pub(crate) type Whole = Workflow<AtomicU32, u32, u32>;

/// The first time nobody knows whether it happened.
pub(crate) async fn who_knows(cx: Cx<AtomicU32>, value: u32) -> Result<u32, Failure> {
    match cx.fetch_add(1, Ordering::SeqCst) {
        0 => Err(Failure::unknown("no answer")),
        _ => Ok(value + 1),
    }
}

pub(crate) async fn refuse(_: Cx<AtomicU32>, _: u32) -> Result<u32, Failure> {
    Err(Failure::refused("no"))
}

pub(crate) async fn undo(cx: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
    who_knows(cx, 0).await.map(drop)
}

pub(crate) async fn add(_: Cx<AtomicU32>, value: u32) -> Result<u32, Failure> {
    Ok(value + 1)
}

/// People who look at the execution `e` of a workflow that waits for them.
pub(crate) struct Desk {
    pub(crate) kim: Client<MemoryStore>,
    pub(crate) lee: Client<MemoryStore>,
    pub(crate) workflow: Whole,
}

impl Desk {
    pub(crate) async fn new(workflow: Whole) -> Self {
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

    pub(crate) async fn outcome(&self) -> Outcome<u32> {
        self.kim.wait(&self.workflow, "e").await.unwrap()
    }

    pub(crate) async fn revision(&self) -> u64 {
        self.kim.explain("e").await.unwrap().summary.revision
    }

    pub(crate) async fn settles(
        &self,
        who: &Client<MemoryStore>,
        decision: Decision,
    ) -> Result<Acted, ActError> {
        let step = "a".to_owned();
        let action = Action::Settle { step, decision };
        who.act("e", self.revision().await, action, "I looked")
            .await
    }

    pub(crate) async fn approves(&self, who: &Client<MemoryStore>) -> Result<Acted, ActError> {
        let revision = self.revision().await;
        who.act("e", revision, Action::Approve, "").await
    }
}

pub(crate) fn once() -> Whole {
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
    sleep(Duration::from_secs(1)).await;
    let stream = local.open(&workflow, "e", &1).await.unwrap();
    let paused = client.pause("e").await;
    assert!(matches!(paused, Err(ActError::NotApplicable(_))));
    client.cancel("e").await.unwrap();
    let outcome = stream.outcome().await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Cancelled { .. })));
    // Nor done again by somebody who does not take its items.
    let seen = client.explain("e").await.unwrap();
    assert_eq!(seen.offers.len(), 0, "{seen:?}");
    let new_id = "f".into();
    let revision = seen.summary.revision;
    let again = client.act("e", revision, Action::Restart { new_id }, "why");
    assert!(matches!(again.await, Err(ActError::NotApplicable(_))));
}

impl Desk {
    /// One proposes it and the other one approves it.
    async fn both(&self, id: &str, action: Action) -> Result<Acted, ActError> {
        let revision = self.kim.explain(id).await.unwrap().summary.revision;
        let proposed = self.kim.act(id, revision, action, "I looked").await;
        let Ok(Acted::Proposed { revision }) = proposed else {
            return proposed;
        };
        self.lee.act(id, revision, Action::Approve, "").await
    }

    async fn gives(
        &self,
        step: &str,
        value: impl Into<serde_json::Value>,
    ) -> Result<Acted, ActError> {
        let (step, decision) = (step.to_owned(), Decision::Happened(value.into()));
        self.both("e", Action::Settle { step, decision }).await
    }
}

fn not_applicable<T>(why: &str) -> Result<T, ActError> {
    Err(ActError::NotApplicable(why.to_owned()))
}

fn held(step: &str, reason: &str) -> Outcome<u32> {
    let (step, reason) = (step.to_owned(), reason.to_owned());
    Outcome::Held(vec![Held { step, reason }])
}

#[tokio::test(start_paused = true)]
async fn ops_010_an_execution_is_closed_as_it_is() {
    async fn never(_: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
        panic!("nothing is undone")
    }
    let child = Begun::new("w").step("b", add).undo(never);
    let child = child.step("a", who_knows).build();
    let desk = Desk::new(child.clone()).await;
    let revision = desk.revision().await + 1;
    let alone = desk.kim.act("e", revision - 1, Action::Close, " ").await;
    assert_eq!(alone, not_applicable("a decision needs a reason"));
    let alone = desk.kim.act("e", revision - 1, Action::Close, "gone").await;
    assert_eq!(alone, Ok(Acted::Proposed { revision }));
    assert_eq!(desk.outcome().await, held("a", "no answer"));
    let proposal = desk.kim.explain("e").await.unwrap().proposal.unwrap();
    assert_eq!(proposal.action, Action::Close);
    let revision = revision + 1;
    assert_eq!(
        desk.approves(&desk.lee).await,
        Ok(Acted::Applied { revision })
    );
    let end = End::Closed {
        by: Caller::new("kim").actor(),
        reason: "gone".to_owned(),
    };
    assert_eq!(desk.outcome().await, Outcome::Ended(end));
    let seen = desk.kim.explain("e").await.unwrap();
    assert_eq!(seen.summary.state, Phase::Closed);
    assert_eq!(seen.summary.reason.as_deref(), Some("gone"));
    assert!(seen.summary.ended_at.is_some() && seen.offers.is_empty());
    let again = desk.both("e", Action::Close).await;
    assert_eq!(again, not_applicable("it does not wait for a person"));

    // Not while a runner looks at it.
    let desk = Desk::new(once()).await;
    let loaded = desk.kim.store.load(None, "e").await.unwrap();
    let mut head = loaded.unwrap().head;
    assert!(head.may_close());
    head.owner = Some(Uuid::new_v4());
    assert!(!head.may_close());

    // Not while something in it goes on, or if it was only paused.
    let lanes = (
        Begun::new("x").step("a", who_knows).build(),
        Begun::new("y").sleep("s", Duration::from_secs(60)).build(),
    );
    let workflow = Begun::new("p")
        .all("l", lanes)
        .step("b", async |_, (a, _)| Ok(a));
    let workflow = workflow.build();
    let parent = Begun::new("parent").child("c", &child).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(workflow.clone()).with(parent.clone());
    let runner = Runner::new(&client, AtomicU32::new(0), flows.with(child));
    tokio::spawn(runner.run(pending()));
    client.start(&workflow, "e", &1).await.unwrap();
    let desk = Desk {
        kim: client.by(Caller::new("kim")),
        lee: client.by(Caller::new("lee")),
        workflow,
    };
    sleep(Duration::from_secs(1)).await;
    let seen = client.explain("e").await.unwrap();
    assert_eq!(seen.summary.state, Phase::Held);
    assert!(seen.offers.iter().all(|offer| offer.action != "close"));
    let early = desk.both("e", Action::Close).await;
    assert_eq!(early, not_applicable("it does not wait for a person"));
    desk.outcome().await;
    let closed = desk.both("e", Action::Close).await;
    assert!(matches!(closed, Ok(Acted::Applied { .. })));

    // Who waited for it cannot know what is left. Its attempt is the second one,
    // and the step works.
    client.start(&parent, "p", &1).await.unwrap();
    assert!(matches!(
        client.wait(&parent, "p").await,
        Ok(Outcome::Ended(_))
    ));
}

#[tokio::test(start_paused = true)]
async fn ops_010_without_its_definition() {
    let old = Begun::new("w").step("a", add).build();
    let new = Begun::new("w").version("2").step("b", add).build();
    let client = Client::new(MemoryStore::new());
    client.start(&old, "e", &1).await.unwrap();
    let parent = Begun::new("parent").child("c", &old).build();
    client.start(&parent, "p", &1).await.unwrap();
    let flows = Flows::new().with(new).with(parent.clone());
    let runner = Runner::new(&client, AtomicU32::new(0), flows);
    tokio::spawn(runner.run(pending()));
    let desk = Desk {
        kim: client.by(Caller::new("kim")),
        lee: client.by(Caller::new("lee")),
        workflow: old,
    };
    sleep(Duration::from_secs(120)).await;
    let awaited = client.explain("p").await.unwrap().awaited;
    let child = awaited[0].execution.clone().unwrap();
    for id in ["e", &child] {
        let seen = client.explain(id).await.unwrap();
        assert_eq!(seen.summary.state, Phase::Held, "{:?}", seen.summary);
        let closed = desk.both(id, Action::Close).await;
        assert!(matches!(closed, Ok(Acted::Applied { .. })));
    }
    // Who waited for it cannot know what is left.
    let why = "it was closed as it was by kim: I looked";
    assert_eq!(client.wait(&parent, "p").await.unwrap(), held("c", why));
}

/// Two do `e` again after they have read the same of it.
pub(crate) async fn written_only_once<A: Send + Sync + 'static, S: Store>(
    client: &Client<S>,
    workflow: &Workflow<A, u32, u32>,
) {
    let new = async |id| {
        let input = Json::of(&1).unwrap();
        let new = client.prepare_json(&workflow.plan, id, input).await;
        let loaded = client.store.load(None, "e").await.unwrap().unwrap();
        (loaded, new.unwrap())
    };
    let (first, second) = (new("first").await, new("second").await);
    let (loaded, prepared) = first;
    client.start_again(loaded, prepared, None).await.unwrap();
    let (loaded, prepared) = second;
    assert!(client.start_again(loaded, prepared, None).await.is_err());
    assert!(client.explain("first").await.is_ok());
    assert!(client.explain("second").await.is_err());
}

#[tokio::test(start_paused = true)]
async fn ops_011_done_again_by_whoever_looks_after_it() {
    let failing = Begun::new("w").step("a", refuse).build();
    let client = Client::new(MemoryStore::new());
    let runner = Runner::new(
        &client,
        AtomicU32::new(0),
        Flows::new().with(failing.clone()),
    );
    tokio::spawn(runner.run(pending()));
    let mut owner = Caller::new("park");
    owner.tenant = Some("one".into());
    client.by(owner).start(&failing, "e", &1).await.unwrap();
    client.wait(&failing, "e").await.unwrap();
    let desk = Desk {
        kim: client.by(Caller::new("kim")),
        lee: client.by(Caller::new("lee")),
        workflow: failing.clone(),
    };
    let again = |id: &str| Action::Restart { new_id: id.into() };
    let offers = client.explain("e").await.unwrap().offers;
    let [offer] = &offers[..] else {
        panic!("{offers:?}")
    };
    assert_eq!((offer.action, offer.needs_approval), ("restart", false));
    assert_eq!(offer.reason.as_deref(), Some("no"));

    let revision = desk.revision().await + 1;
    let applied = desk.both("e", again("f")).await;
    assert_eq!(applied, Ok(Acted::Applied { revision }));
    let seen = client.explain("f").await.unwrap().summary;
    let who = (seen.caller.subject.as_str(), seen.tenant.as_deref());
    assert_eq!(who, ("kim", Some("one")));
    let origin = &client.history("f").await.unwrap()[0];
    assert_eq!(origin.execution.as_deref(), Some("e"));
    let last = client.history("e").await.unwrap().pop().unwrap();
    assert_eq!(
        (last.what.as_str(), last.execution.as_deref()),
        ("restarted", Some("f"))
    );
    assert_eq!(
        client.explain("e").await.unwrap().summary.state,
        Phase::Failed
    );

    // A tool proposes it, and it is the one that starts it.
    let tool = tool_at(&desk);
    let proposed = tool.act("e", revision, again("g"), "it was down").await;
    let revision = revision + 1;
    assert_eq!(proposed, Ok(Acted::Proposed { revision }));
    let proposal = client.explain("e").await.unwrap().proposal.unwrap();
    assert_eq!(proposal.action, again("g"));
    assert!(client.explain("g").await.is_err());
    desk.approves(&desk.lee).await.unwrap();
    let caller = client.explain("g").await.unwrap().summary.caller;
    assert_eq!((caller.subject.as_str(), caller.agent), ("bot", true));
    let last = client.history("e").await.unwrap().pop().unwrap();
    assert_eq!(last.by.unwrap().subject, "bot");
    assert_eq!(last.approved_by.unwrap().subject, "lee");

    // The library's own function leaves the same note, and only once.
    let revision = desk.revision().await + 1;
    for _ in 0..2 {
        client.restart(&failing, "e", "h").await.unwrap();
        assert_eq!(desk.revision().await, revision);
    }

    // Two people at the same moment.
    let both = [&desk.kim, &desk.lee].map(|who| {
        let id = &who.caller.subject;
        who.act("e", revision, again(id), "it is up again")
    });
    let [first, second] = both;
    let revision = revision + 1;
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first, Ok(Acted::Applied { revision }));
    assert_eq!(second, Err(ActError::Stale { revision }));
    assert!(client.explain("kim").await.is_ok());
    assert!(client.explain("lee").await.is_err());

    // The one that is slower has read what is not so any more.
    written_only_once(&client, &failing).await;
    let revision = revision + 1;
    assert_eq!(desk.revision().await, revision);

    // Both, or neither.
    let bad = desk.both("e", again("a/b")).await;
    assert_eq!(bad, not_applicable(&StartError::BadId.to_string()));
    client.start(&failing, "taken", &1).await.unwrap();
    let taken = desk.both("e", again("taken")).await;
    assert_eq!(taken, not_applicable(&StartError::IdTaken.to_string()));
    client.set_mode(Mode::Draining, "why").await.unwrap();
    let closed = desk.both("e", again("i")).await;
    assert_eq!(
        closed,
        not_applicable(&StartError::NotAccepting.to_string())
    );
    assert_eq!(desk.revision().await, revision);
    client.set_mode(Mode::Open, "why").await.unwrap();

    let desk = Desk::new(once()).await;
    let why = StartError::NotApplicable.to_string();
    assert_eq!(desk.both("e", again("f")).await, not_applicable(&why));
}

#[tokio::test(start_paused = true)]
async fn ops_012_a_proposal_is_turned_down() {
    let desk = Desk::new(once()).await;
    let rejects = async |who: &Client<MemoryStore>| {
        who.act("e", desk.revision().await, Action::Reject, "no")
            .await
    };
    let nothing = rejects(&desk.lee).await;
    assert_eq!(nothing, not_applicable("nothing waits for approval"));
    let tool = tool_at(&desk);
    // Whoever made it, and anybody else.
    for who in [&desk.kim, &desk.lee] {
        let before = desk.outcome().await;
        desk.settles(&desk.kim, Decision::RunAgain).await.unwrap();
        assert_eq!(rejects(&tool).await, Err(ActError::Forbidden));
        let revision = desk.revision().await + 1;
        assert_eq!(rejects(who).await, Ok(Acted::Applied { revision }));
        assert_eq!(desk.outcome().await, before);
        assert_eq!(desk.kim.explain("e").await.unwrap().proposal, None);
        let approved = desk.approves(&desk.lee).await;
        assert_eq!(approved, not_applicable("nothing waits for approval"));
    }
    desk.settles(&tool, Decision::RunAgain).await.unwrap();
    assert!(rejects(&tool).await.is_ok(), "its own");
    let last = desk.kim.history("e").await.unwrap().pop().unwrap();
    let words = (last.what.as_str(), last.reason.as_deref());
    assert_eq!(words, ("rejected", Some("no")));
}

#[tokio::test(start_paused = true)]
async fn ops_013_a_value_that_nothing_can_read() {
    const UNREAD: &str = "this build cannot read a value the step needs";
    // For a step, and for the result.
    let two = Begun::new("w").step("a", who_knows).step("b", add).build();
    for (workflow, step, end) in [(two, "b", 8), (once(), "a", 7)] {
        let desk = Desk::new(workflow).await;
        desk.gives("a", "seven").await.unwrap();
        assert_eq!(desk.outcome().await, held(step, UNREAD));
        // It is looked at again after a minute, and is not better then.
        sleep(Duration::from_secs(100)).await;
        assert_eq!(desk.outcome().await, held(step, UNREAD));
        let offers = desk.kim.explain("e").await.unwrap().offers;
        let offers: Vec<_> = offers
            .iter()
            .map(|offer| (offer.action, offer.step.as_deref(), offer.needs_approval))
            .collect();
        assert_eq!(
            offers,
            [("happened", Some("a"), true), ("close", None, true)]
        );
        // A deployment asks the same.
        let flows = Flows::new().with(desk.workflow.clone());
        let misfits = desk.kim.check(&flows).await.unwrap().unfit;
        assert_eq!((misfits.len(), misfits[0].step.as_deref()), (1, Some(step)));
        // Once more a wrong one.
        desk.gives("a", "7").await.unwrap();
        assert_eq!(desk.outcome().await, held(step, UNREAD));
        desk.gives("a", 7).await.unwrap();
        assert_eq!(desk.outcome().await, Outcome::Ended(End::Completed(end)));
        let ended = desk.gives("a", 9).await;
        let why = "the step does not wait for a decision";
        assert_eq!(ended, not_applicable(why));
    }

    // Once something has used it, it stays.
    async fn unsure(_: Cx<AtomicU32>, _: u32) -> Result<u32, Failure> {
        Err(Failure::unknown("no answer"))
    }
    let workflow = Begun::new("w").step("a", unsure).step("b", unsure).build();
    let desk = Desk::new(workflow).await;
    desk.gives("a", 7).await.unwrap();
    assert_eq!(desk.outcome().await, held("b", "no answer"));
    let used = desk.gives("a", 8).await;
    assert_eq!(
        used,
        not_applicable("the step does not wait for a decision")
    );
}
