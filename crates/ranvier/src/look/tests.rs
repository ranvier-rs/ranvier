//! The rules of `docs/spec/operate.md` about what people see.

use super::{Filter, Offer, Prospect, StepState};
use crate::caller::Caller;
use crate::client::Client;
use crate::machine::plan::Retry;
use crate::machine::view::Phase;
use crate::operate::Decision;
use crate::operate::tests::{Begun, Desk, add, once, refuse, undo, who_knows};
use crate::runner::{Flows, Runner};
use crate::signal::{Answer, Signal};
use crate::step::{Cx, Failure};
use crate::store::MemoryStore;
use std::future::pending;
use std::sync::atomic::AtomicU32;
use std::time::Duration;
use tokio::time::sleep;

#[tokio::test(start_paused = true)]
async fn ops_005_what_can_be_decided() {
    let desk = Desk::new(once()).await;
    let explained = desk.kim.explain("e").await.unwrap();
    let summary = &explained.summary;
    assert_eq!(summary.state, Phase::Held);
    let texts = [
        &summary.id,
        &summary.workflow,
        summary.step.as_ref().unwrap(),
        summary.reason.as_ref().unwrap(),
        &summary.caller.subject,
    ];
    let expected = ["e", "w", "a", "no answer", "ranvier:system"];
    assert_eq!(texts, expected);
    // The key is random: see below.
    let given = |mut offers: Vec<Offer>| {
        for offer in &mut offers {
            offer.idempotency_key = None;
            offer.leads_to = None;
        }
        offers
    };
    let offer = |action, needs_approval| Offer {
        action,
        step: Some("a".into()),
        reason: Some("no answer".into()),
        leads_to: None,
        undo: false,
        idempotency_key: None,
        needs_approval,
    };
    let all = |again| {
        vec![
            offer("happened", true),
            offer("did_not_happen", true),
            offer("run_again", again),
            Offer {
                step: None,
                ..offer("close", true)
            },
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
        (ended.summary.state, ended.offers.len()),
        (Phase::Completed, 0)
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
        assert_eq!(offers.len(), 4);
        for offer in &offers[..3] {
            assert_eq!((offer.step.as_deref(), offer.undo), (Some("a"), of_undo));
            assert_eq!(offer.idempotency_key, offer.reason);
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
    sleep(Duration::from_secs(1)).await;
    let explained = client.explain("e").await.unwrap();
    assert_eq!(explained.summary.state, Phase::Waiting);
    let waits = |step: &StepState| step.state == "waiting";
    assert_eq!(explained.steps.iter().filter(|step| waits(step)).count(), 3);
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

/// What the steps of `e` are, and where each decision leads to.
async fn seen(client: &Client<MemoryStore>) -> (Vec<String>, Vec<String>) {
    let explained = client.explain("e").await.unwrap();
    let steps = explained.steps.iter();
    let steps = steps.map(|step| format!("{} {}", step.step, step.state));
    let leads = |offer: &Offer| {
        let Prospect {
            state,
            step,
            undoes,
        } = offer.leads_to.as_ref()?;
        let step = step.as_deref().unwrap_or("-");
        Some(format!("{}: {state} {step} {undoes:?}", offer.action))
    };
    (
        steps.collect(),
        explained.offers.iter().filter_map(leads).collect(),
    )
}

#[tokio::test(start_paused = true)]
async fn ops_016_how_far_it_has_come_and_where_it_goes() {
    async fn sum(_: Cx<AtomicU32>, all: Vec<u32>) -> Result<u32, Failure> {
        Ok(all.into_iter().sum())
    }
    async fn both(_: Cx<AtomicU32>, (one, two): (u32, u32)) -> Result<Vec<u32>, Failure> {
        Ok(vec![one, two])
    }
    async fn fine(_: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
        Ok(())
    }
    let lanes = (
        Begun::new("x").step("b", add).undo(fine).build(),
        Begun::new("y").step("c", add).build(),
    );
    let workflow = Begun::new("w")
        .step("a", add)
        .undo(fine)
        .all("l", lanes)
        .step("d", both)
        .step(
            "e",
            async |_: Cx<AtomicU32>, _: Vec<u32>| -> Result<Vec<u32>, Failure> {
                Err(Failure::unknown("no answer"))
            },
        )
        .each("m", 4, Begun::new("i").step("g", add).build())
        .step("f", sum)
        .build();
    let desk = Desk::new(workflow).await;
    let (steps, leads) = seen(&desk.kim).await;
    let expected = [
        "a completed",
        "l/x/b completed",
        "l/y/c completed",
        "d completed",
        "e unknown",
        "m not_started",
        "f not_started",
    ];
    assert_eq!(steps, expected);
    let expected = [
        "happened: ready m/0/g []",
        r#"did_not_happen: failed e ["l/x/b", "a"]"#,
        "run_again: ready e []",
    ];
    assert_eq!(leads, expected);
}

#[tokio::test(start_paused = true)]
async fn ops_016_a_step_and_its_undo() {
    async fn refuses(_: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
        Err(Failure::refused("no"))
    }
    let workflow = Begun::new("w")
        .step("a", add)
        .undo(undo)
        .step("b", add)
        .undo(refuses)
        .step("c", refuse)
        .step("d", add)
        .build();
    let desk = Desk::new(workflow).await;
    let (steps, leads) = seen(&desk.kim).await;
    // One that does not work is in the way of no other.
    let expected = [
        "a undo_failed",
        "b undo_failed",
        "c refused",
        "d not_started",
    ];
    assert_eq!(steps, expected);
    let expected = [
        // Those about `a`, and those about `b`.
        "happened: held b []",
        "did_not_happen: held b []",
        r#"run_again: held b ["a"]"#,
        "happened: held a []",
        "did_not_happen: held a []",
        r#"run_again: held a ["b"]"#,
    ];
    assert_eq!(leads, expected);
    desk.kim
        .settle("e", "b", Decision::DidNotHappen)
        .await
        .unwrap();
    desk.outcome().await;
    let (steps, _) = seen(&desk.kim).await;
    let expected = ["a undo_failed", "b left", "c refused", "d not_started"];
    assert_eq!(steps, expected);
    desk.kim.settle("e", "a", Decision::RunAgain).await.unwrap();
    desk.outcome().await;
    let (steps, _) = seen(&desk.kim).await;
    assert_eq!(steps[0], "a undone");
}

#[tokio::test(start_paused = true)]
async fn ops_016_what_a_step_is_at() {
    async fn slow(_: Cx<AtomicU32>, _: u32) -> Result<u32, Failure> {
        sleep(Duration::from_secs(5)).await;
        Err(Failure::temporary("no"))
    }
    async fn slowly(_: Cx<AtomicU32>, _: u32, _: u32) -> Result<(), Failure> {
        sleep(Duration::from_secs(5)).await;
        Ok(())
    }
    let retry = Retry::attempts(2).every(Duration::from_secs(10));
    let held = Begun::new("held").step("a", add).undo(slowly);
    let held = held.step("b", slow).retry(retry).hold_on_refusal().build();
    let undone = Begun::new("undone").step("a", add).undo(slowly);
    let undone = undone.step("b", refuse).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new().with(held.clone()).with(undone.clone());
    tokio::spawn(Runner::new(&client, AtomicU32::new(0), flows).run(pending()));
    client.start(&held, "e", &1).await.unwrap();
    for (seconds, state) in [(2, "running"), (5, "waiting"), (20, "refused")] {
        sleep(Duration::from_secs(seconds)).await;
        let (steps, _) = seen(&client).await;
        assert_eq!(steps, ["a completed".to_owned(), format!("b {state}")]);
    }
    client.start(&undone, "f", &1).await.unwrap();
    sleep(Duration::from_secs(2)).await;
    let steps = client.explain("f").await.unwrap().steps;
    assert_eq!((steps[0].state, steps[1].state), ("undoing", "refused"));
}

#[tokio::test(start_paused = true)]
async fn ops_013_a_value_is_offered_only_once() {
    let workflow = Begun::new("w")
        .step("a", async |_: Cx<AtomicU32>, _| -> Result<u32, _> {
            Err(Failure::unknown("no answer"))
        })
        .undo(undo)
        .step("b", refuse)
        .build();
    let desk = Desk::new(workflow).await;
    let given = Decision::Happened(7.into());
    desk.settles(&desk.kim, given).await.unwrap();
    desk.approves(&desk.lee).await.unwrap();
    desk.outcome().await;
    // The step was used, and its undo is what waits now.
    let offers = desk.kim.explain("e").await.unwrap().offers;
    let offers: Vec<_> = offers.iter().map(|it| (it.action, it.undo)).collect();
    let expected = [
        ("happened", true),
        ("did_not_happen", true),
        ("run_again", true),
        ("close", false),
    ];
    assert_eq!(offers, expected);
}

#[tokio::test(start_paused = true)]
async fn ops_014_what_has_happened() {
    let desk = Desk::new(once()).await;
    let begin = desk.kim.explain("e").await.unwrap().summary.started_at;
    sleep(Duration::from_secs(60)).await;
    let secret = Decision::Happened("a secret".into());
    desk.settles(&desk.kim, secret).await.unwrap();
    desk.approves(&desk.lee).await.unwrap();
    desk.outcome().await;
    desk.settles(&desk.kim, Decision::Happened(7.into()))
        .await
        .unwrap();
    desk.approves(&desk.lee).await.unwrap();
    desk.outcome().await;
    let history = desk.kim.history("e").await.unwrap();
    let line = |event: &super::Event| {
        let who = |who: &Option<crate::caller::Actor>| {
            who.as_ref()
                .map_or("-".to_owned(), |who| who.subject.clone())
        };
        let text = |text: &Option<String>| text.clone().unwrap_or("-".into());
        format!(
            "{} {} {} {} {} {} {}",
            (event.at - begin) / 1000,
            event.what,
            text(&event.detail),
            text(&event.step),
            text(&event.reason),
            who(&event.by),
            who(&event.approved_by),
        )
    };
    let lines: Vec<_> = history.iter().map(line).collect();
    let expected = [
        "0 started - - - ranvier:system -",
        "0 began once a - - -",
        "0 unknown - a no answer - -",
        "60 proposed settle happened a I looked kim -",
        "60 settled happened a I looked kim lee",
        "60 proposed settle happened a I looked kim -",
        "60 settled happened a I looked kim lee",
        "60 ended completed - - - -",
    ];
    assert_eq!(lines, expected);
    assert_eq!(history[1].attempt, Some(1));
    let all = serde_json::to_string(&history).unwrap();
    assert!(!all.contains("secret"), "{all}");
    let missing = desk.kim.history("x").await;
    assert_eq!(missing, Err(crate::store::StoreError::NotFound));
}

#[tokio::test(start_paused = true)]
async fn ops_015_the_executions_there_are() {
    let done = Begun::new("done").step("a", add).build();
    let open = once();
    let parent = Begun::new("parent").child("c", &done).build();
    let client = Client::new(MemoryStore::new());
    let flows = Flows::new()
        .with(done.clone())
        .with(open.clone())
        .with(parent.clone());
    let runner = Runner::new(&client, AtomicU32::new(0), flows);
    let of = |tenant: &str| {
        let mut caller = Caller::new("park");
        caller.tenant = Some(tenant.into());
        client.by(caller)
    };
    of("one").start(&open, "a", &1).await.unwrap();
    of("one").start(&done, "b", &1).await.unwrap();
    client.start(&parent, "c", &1).await.unwrap();
    sleep(Duration::from_secs(100)).await;
    of("two").start(&done, "d", &1).await.unwrap();
    tokio::spawn(runner.run(pending()));
    sleep(Duration::from_secs(100)).await;
    client.start(&done, "e", &1).await.unwrap();
    client.wait(&done, "e").await.unwrap();

    let ids = async |client: &Client<MemoryStore>, filter: Filter| {
        let list = client.list(&filter).await.unwrap();
        let ids = list.executions.into_iter().map(|it| it.id);
        (ids.collect::<Vec<_>>(), list.next)
    };
    let all = Filter::default;
    let (every, next) = ids(&client, all()).await;
    let child = every.last().unwrap().clone();
    assert_eq!(
        (every, next),
        (
            vec![
                "a".into(),
                "b".into(),
                "c".into(),
                "d".into(),
                "e".into(),
                child.clone()
            ],
            None
        )
    );
    for (filter, expected) in [
        (
            Filter {
                workflow: Some("done".into()),
                ..all()
            },
            vec!["b", "d", "e", &child],
        ),
        (
            Filter {
                state: Some(Phase::Held),
                ..all()
            },
            vec!["a"],
        ),
        (
            Filter {
                state: Some(Phase::Completed),
                ..all()
            },
            vec!["b", "c", "d", "e", &child],
        ),
        (
            Filter {
                tenant: Some("one".into()),
                ..all()
            },
            vec!["a", "b"],
        ),
        (
            Filter {
                parent: Some("c".into()),
                ..all()
            },
            vec![&child],
        ),
        (
            Filter {
                unfinished: true,
                ..all()
            },
            vec!["a"],
        ),
        (
            Filter {
                unchanged_for: Some(Duration::from_secs(90)),
                ..all()
            },
            vec!["a", "b", "c", "d", &child],
        ),
        (
            Filter {
                after: "c".into(),
                workflow: Some("done".into()),
                ..all()
            },
            vec!["d", "e", &child],
        ),
    ] {
        assert_eq!(ids(&client, filter.clone()).await.0, expected, "{filter:?}");
    }
    // One page after the other.
    let mut filter = Filter { limit: 2, ..all() };
    let mut pages = Vec::new();
    loop {
        let (page, next) = ids(&client, filter.clone()).await;
        pages.push(page.len());
        let Some(next) = next else { break };
        filter.after = next;
    }
    assert_eq!(pages, [2, 2, 2]);
    assert_eq!(ids(&client, Filter { limit: 0, ..all() }).await.0, ["a"]);
    // A tenant has nothing but its own.
    let one = of("one");
    assert_eq!(ids(&one, all()).await.0, ["a", "b"]);
    let other = Filter {
        tenant: Some("two".into()),
        ..all()
    };
    assert!(ids(&one, other).await.0.is_empty());

    let list = client.list(&all()).await.unwrap().executions;
    for summary in list {
        let same = client.explain(&summary.id).await.unwrap().summary;
        assert_eq!(summary, same);
        let has_ended = summary.ended_at.is_some();
        assert_eq!(has_ended, summary.state.has_ended());
    }
    let strict = Client::new(MemoryStore::new().tenant_required());
    let forgotten = strict.list(&all()).await;
    assert_eq!(forgotten, Err(crate::store::StoreError::TenantRequired));
}

#[tokio::test(start_paused = true)]
async fn ops_017_the_runners_and_their_definitions() {
    let of = |version| Begun::new("w").version(version).step("a", add).build();
    let client = Client::new(MemoryStore::new());
    let mut red = Caller::new("ann");
    red.tenant = Some("red".into());
    let red = client.by(red);
    client.start(&of("1"), "e", &1).await.unwrap();
    red.start(&of("1"), "f", &1).await.unwrap();
    assert!(client.runners().await.unwrap().is_empty());

    let other = Begun::new("b").step("a", add).build();
    let flows = Flows::new().with(of("2")).with(other);
    let runner = Runner::new(&client, AtomicU32::new(0), flows);
    let handle = runner.handle();
    let unfit = handle.check().await.unwrap().unfit;
    assert_eq!(unfit.len(), 2, "of all tenants: {unfit:?}");
    let running = tokio::spawn(runner.run(pending()));
    sleep(Duration::from_secs(1)).await;
    let alive = client.runners().await.unwrap();
    assert_eq!(alive.len(), 1);
    assert!(alive[0].name.ends_with(&std::process::id().to_string()));
    let has = alive[0].definitions.iter();
    let has: Vec<_> = has.map(|it| (&*it.workflow, &*it.version)).collect();
    assert_eq!(has, [("b", "1"), ("w", "2")]);
    let seen = red.runners().await.unwrap();
    assert_eq!((&*seen[0].name, seen[0].definitions.len()), ("", 2));

    let goes_on = client.definition("e").await.unwrap();
    assert_eq!((&*goes_on.workflow, &*goes_on.version), ("w", "1"));
    assert_eq!(goes_on.fingerprint, of("1").plan.fingerprint());
    assert_eq!(goes_on.plan["name"], "w");
    let hidden = red.definition("e").await;
    assert_eq!(hidden, Err(crate::StoreError::NotFound));
    red.definition("f").await.unwrap();

    running.abort();
    _ = running.await;
    sleep(Duration::from_secs(31)).await;
    assert!(client.runners().await.unwrap().is_empty());
}
