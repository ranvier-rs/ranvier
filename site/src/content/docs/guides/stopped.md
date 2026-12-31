---
title: Handling stopped executions
description: See where an execution stands, decide about a held step, and close, cancel, or restart an execution
---

An execution stops and waits for an operator when going on by itself could cause harm: running a side effect twice, or
undoing one that may never have happened. A side effect is anything a step does outside the journal, such as charging
a card or sending an email. The execution is then `held`. The usual causes:

- A step that must not run twice may or may not have had its side effect: it returned `Failure::unknown`, panicked,
  timed out, or its process crashed.
- A repeatable step used up all its attempts without getting a result.
- An undo (compensation) failed.
- The process crashed three times during the same step.

A step that returns `Failure::refused` does not hold the execution: the steps before it are undone, and the execution
ends as `failed`.

## Getting notified

Nobody watches a dashboard all day. The workflow you register with `on_trouble` starts whenever an execution becomes
`held` or fails. It receives a `Trouble` with the execution, its state, and the reason, and can send a message. In the
[alert example](/guides/database/) it writes to a file:

```rust title="examples/alert-delivery/src/main.rs" items="report operators"
/// Somebody has to be notified in another way than by the webhook that does not
/// work. Here that is a file.
async fn report(cx: Cx<App>, trouble: Trouble) -> std::result::Result<String, Failure> {
    let Trouble {
        execution, state, ..
    } = trouble;
    let reason = trouble.reason.unwrap_or_default();
    let alert = Alert {
        rule: "somebody has to look".into(),
        text: format!("{execution} is {state}: {reason}"),
    };
    write(cx, alert).await
}

/// Started for every execution that fails or waits for an operator.
fn operators() -> Workflow<App, Trouble, String> {
    Flow::new("operators").step("report", report).build()
}
```

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// In production, a runner runs in every process of the service until the process ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook must not block the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

This applies to every workflow in the store. A notification is never lost and never sent twice, even if a process
crashes in between. If no runner has an `on_trouble` workflow at the moment, the notification is sent later, once one
does. Nothing that happened before the store first saw an `on_trouble` workflow is reported. If the notification itself
fails, nobody is told, so have another way to check that your messages arrive.

## Inspecting an execution

`client.explain(id)` returns an `Explanation`:

- `summary`: the state of the execution, the current step, the reason, who started it and when, and the `revision`
  (a number that grows with every write; a decision names it);
- `steps`: how far each step has come;
- `offers`: what an operator can do, whether a second person has to approve it, the idempotency key of the step, and
  in `leads_to` what follows: the state of the execution afterward, and which steps are undone;
- `awaited`: the steps that wait for a signal, a timer, or a child execution, and until when;
- `proposal`: an action that someone has proposed and that waits for approval.

`client.history(id)` returns every event with its time, who caused it, and the reason, but without the input and
output values. `client.list(&filter)` finds executions by state, workflow, tenant, and more, 50 per page unless you
set another limit.

All of this can be serialized, and none of it needs the workflow code: an admin page for your colleagues, or a tool,
needs only the database. The [operate example](https://github.com/ranvier-rs/ranvier/tree/main/examples/operate) is
such a tool, and the same operations are available [over HTTP](/guides/operators/). This is how it lists every held
execution:

```rust title="examples/operate/src/desk.rs" items="list"
/// Everything that waits for an operator, one line for each.
pub(crate) async fn list<S: Store>(client: &Client<S>, workflow: Option<&str>) -> Result<String> {
    let mut filter = Filter {
        workflow: workflow.map(ToOwned::to_owned),
        state: Some(Phase::Held),
        ..Filter::default()
    };
    let mut text = String::new();
    loop {
        let page = client.list(&filter).await?;
        for it in page.executions {
            let step = it.step.unwrap_or_default();
            let reason = it.reason.unwrap_or_default();
            writeln!(text, "{} {}: {step}: {reason}", it.workflow, it.id)?;
        }
        match page.next {
            Some(next) => filter.after = next,
            None => return Ok(text),
        }
    }
}
```

Executions are listed in the order of their IDs. Unfinished executions are found quickly, however many have finished.
A filter that also matches finished executions reads through them until the page is full.

| State | Meaning |
|---|---|
| `ready`, `running` | Moving on by itself |
| `waiting` | Waiting for the next attempt, a timer, [a signal, or a child execution](/guides/larger/) |
| `held` | Waiting for an operator's decision |
| `paused` | Paused by someone. `client.resume(id)` lets it continue |
| `completed`, `failed`, `cancelled`, `closed` | Finished |

## Deciding about a held step

First find out what actually happened. If the bank did not respond, ask the bank about the idempotency key that the
step sent it. Then record your decision:

| Decision | Meaning | Then |
|---|---|---|
| `Happened(value)` | The side effect happened, and `value` is its result | The next step starts with `value` |
| `DidNotHappen` | The side effect did not happen | The same as after a refusal: the earlier steps are undone |
| `RunAgain` | Run the step again | The step is tried again |

For a held undo, `DidNotHappen` means that the undo did not happen: the step is left as it is, and the other undos go
on.

This is a test from the [order example](/start/). The bank has not responded. Kim looks into it and proposes a
decision, and Lee approves it:

```rust title="examples/order/src/tests.rs" items="two_people_decide_when_the_bank_does_not_answer"
#[tokio::test]
async fn two_people_decide_when_the_bank_does_not_answer() {
    let shop = open();
    let (status, _) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 503);
    assert_eq!(shop.books(), [2, 1, 0, 0]);

    // Kim asks the bank about the idempotency key of the payment. The bank has the
    // money, and Lee approves.
    let kim = shop.client.by(Caller::new("kim"));
    let explained = kim.explain("o-1").await.unwrap();
    assert_eq!(explained.summary.step.as_deref(), Some("charge"));
    let payment = explained.offers[0].idempotency_key.clone().unwrap();
    assert!(shop.shop.books().payments.contains(&payment));
    let paid = serde_json::json!({
        "order": {"item": "book", "card": "silent", "email": "kim@example.com"},
        "payment": payment,
    });
    let action = Action::Settle {
        step: "charge".into(),
        decision: Decision::Happened(paid),
    };
    let revision = explained.summary.revision;
    let acted = kim.act("o-1", revision, action, "the bank has it").await;
    let Ok(Acted::Proposed { revision, .. }) = acted else {
        panic!("{acted:?}");
    };
    let lee = shop.client.by(Caller::new("lee"));
    let acted = lee.act("o-1", revision, Action::Approve, "").await;
    assert!(matches!(acted, Ok(Acted::Applied { .. })), "{acted:?}");

    // A client that sends the request again gets the result.
    let (status, body) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}
```

- A decision names the `revision` it was based on. If anything has been written since, the decision is refused with
  `ActError::Stale`: look at the execution again.
- A decision that could repeat a side effect or leave one behind takes effect only when **another person** approves
  it. Until then nothing changes. Only running a step or an undo again needs no approval, and only if it is repeatable
  or its database transaction was rolled back.
- An automated tool (`Caller::agent`) can propose, but not approve.
- Every decision is recorded in the journal with its reason and who made it.
- `Action::Reject` turns a proposal down. Whoever made the proposal withdraws it the same way.

`Caller` is the user your application has authenticated, and Ranvier trusts that name. The same person must have the
same name wherever their request comes from; otherwise they could approve their own proposal.

### Correcting a value

A value given with `Happened` is not checked when it is given, because only the workflow code knows its type. If the
next step cannot read the value, the execution is held again. Then decide `Happened` for the same step once more. You
can do this until something has used the value, even if the value has the right type and is simply wrong:

```rust title="examples/operate/src/tests.rs" items="a_value_of_the_wrong_type_is_given_again"
#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk {
        client, kim, lee, ..
    } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step expects a string.
    act(&kim, "r-1", &pay("7"), "the bank has it")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    client.wait(&refund(), "r-1").await.unwrap();
    let text = list(&kim, Some("refund")).await.unwrap();
    let why = "this build cannot read a value the step needs";
    assert_eq!(text, format!("refund r-1: tell: {why}\n"));

    act(&kim, "r-1", &pay(r#""p-7""#), "with quotes")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    let end = client.wait(&refund(), "r-1").await.unwrap();
    let told = "we have sent it back: p-7".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(told)));
}
```

## Closing an execution as it is

Some executions can never finish. The code of an old workflow may be gone, the encryption key of its values may have
been deleted, or an undo can never succeed and someone has fixed things by hand. `Action::Close` ends such an
execution. It undoes nothing, needs another person's approval, and works without the workflow code and the key:

```rust title="examples/operate/src/tests.rs" items="an_execution_that_no_code_goes_on_with"
/// The workflow was removed from the service, but one execution was left behind.
#[tokio::test(start_paused = true)]
async fn an_execution_that_no_code_goes_on_with() {
    let client = Client::new(MemoryStore::new());
    let old = Flow::<(), u32, _, _, _>::new("refund").step("mail", async |_, it| Ok(it));
    let old = old.build();
    client.start(&old, "r-0", &30).await.unwrap();
    let flows = Flows::new().with(refund());
    tokio::spawn(Runner::new(&client, (), flows).run(pending()));
    tokio::time::sleep(Duration::from_secs(120)).await;
    let kim = client.by(Caller::new("kim"));
    assert!(list(&kim, None).await.unwrap().starts_with("refund r-0"));

    let close = r#""close""#;
    let said = act(&kim, "r-0", close, "paid by hand").await.unwrap();
    assert_eq!(said, "somebody else has to approve it");
    let lee = client.by(Caller::new("lee"));
    act(&lee, "r-0", APPROVE, "").await.unwrap();
    assert_eq!(list(&kim, None).await.unwrap(), "");
    let end = client.wait(&old, "r-0").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Closed { .. })));
}
```

Write in the reason what was done instead: it is the only record that will be left. An execution can be closed only
when it is `held` and nothing else in it is still running. If a parent execution has a step that waits for the closed
one, nobody knows whether that step happened, so the parent is held in turn.

## Pausing and cancelling

- `client.pause(id)`: no new step starts. A step that is already running finishes, and its result is saved to the
  journal. A [stream](/guides/streams/) cannot be paused while someone is reading it.
- `client.cancel(id)`: the completed steps are undone. If the outcome of a step is unknown, the execution first waits
  for a decision about that step.

## Restarting an execution

A failed or cancelled execution has already undone its steps. Once the cause is fixed, `restart` starts a new
execution with the same input. The [payroll example](/guides/people/) does this when a closed month is opened again:

```rust title="examples/payroll/src/tests.rs" items="what_the_month_refuses_is_done_again"
#[tokio::test]
async fn what_the_month_refuses_is_done_again() {
    let client = Client::new(store(old()));
    let payroll = Payroll::default();
    payroll.month().is_closed = true;
    let running = run(&client, &payroll);
    let kim = client.by(hr("kim", "red"));
    let workflow = change_salary();
    kim.start(&workflow, "lee-1", &raise()).await.unwrap();
    let end = kim.wait(&workflow, "lee-1").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Failed { .. })), "{end:?}");
    payroll.month().is_closed = false;
    // Requesting it twice makes one change.
    for _ in 0..2 {
        kim.restart(&workflow, "lee-1", "lee-2").await.unwrap();
    }
    let end = kim.wait(&workflow, "lee-2").await;
    assert_eq!(end, Ok(Outcome::Ended(End::Completed(None))));
    assert_eq!(payroll.month().salaries["lee"], 4200);
    assert_eq!(clean_up(&client).await.unwrap(), 0);
    running.ends().await;
}
```

The new execution begins at the first step and belongs to the same tenant. Its journal records which execution it
restarts, and the journal of the old one records the new ID. Calling `restart` again with the same two IDs is safe:
nothing new is started. If the workflow has a new version by now, its [upgrades](/guides/changing/) convert the input
to what the new version takes.

One case cannot be restarted: a step's result arrived after the step had already been settled without it, and that
result says a side effect may be left behind. `explain` does not offer a restart then. Check the other system, and
start a new execution if that is the right thing to do.

`client.restart` is for application code: it takes the workflow and checks its `allow`. Operators do the same without
the code with `Action::Restart { new_id }`, and anyone who may use your operations page can do that for every
workflow. An automated tool can propose it. A workflow with a stream cannot be restarted this way, because nobody
would receive its items.

## Needing fewer decisions

Every decision an operator has to make is about a step whose side effect the program cannot verify. You get fewer of
them if

- the other service accepts an idempotency key, and the step is `.repeatable()`;
- the step returns `Failure::temporary` when it is certain that nothing happened, for example when no connection could
  be made. The [alert example](/guides/database/) shows this for HTTP;
- the side effect is in your own database. Then `step_tx` commits it together with the journal, so there is never any
  doubt.
