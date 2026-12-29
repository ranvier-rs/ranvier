---
title: When an execution stops
description: Find out how far an execution got, and decide what is to happen
sidebar:
  order: 1
---

An execution stops and waits for a person if going on by itself could do harm: do something twice, or undo
what may not have happened. It is then `held`. The usual reasons:

- A step may have had its effect, but nobody knows: it said `Failure::unknown`, panicked, ran out of time, or its
  process died.
- A step that may be repeated has used up its attempts without an answer.
- An undo did not work.
- The process has died three times during the same step.

A step that is refused does not stop anything: what was done before it is undone, and the execution is `failed`.

## Being told of it

Nobody watches a page all day. A workflow that you give to `on_trouble` is started whenever an execution begins to
wait for a person, or has failed. It gets a `Trouble`, with the execution, its state and the reason, and can send a
message. In the [alert example](/guides/database/) it writes into a file:

```rust title="examples/alert-delivery/src/main.rs" items="report operators"
/// Somebody has to hear of it another way than by the webhook that does not
/// work. Here that is the file.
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

/// It is started for every execution that fails or waits for a person.
fn operators() -> Workflow<App, Trouble, String> {
    Flow::new("operators").step("report", report).build()
}
```

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// A real one runs in every process of the service until that ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook does not hold up the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

This holds for all workflows in the store. It is done once for each time, also if the process dies in between, and if
no runner has such a workflow at the moment, it is done later. What was there before the first of them is not told. If
the message itself cannot be sent, nobody is told of that: have another way to see whether your messages work.

## Where it stands

`client.explain(id)` gives an `Explanation`:

- `summary`: the state of the execution, the step, the reason, who started it and when, and the `revision`;
- `steps`: how far each step has come;
- `offers`: what a person can do, whether another person has to approve it, the idempotency key of the step, and in
  `leads_to` what follows: how the execution stands then, and which steps are undone;
- `awaited`: which steps wait for a signal, a time or another execution, and until when;
- `proposal`: what somebody has proposed already.

`client.history(id)` gives everything that has happened, with the time, the person and the reason of each event, but
without the values. `client.list(&filter)` finds the executions, by state, workflow, tenant and more, 50 at once if
you do not say otherwise.

All of it can be serialized, and none of it needs the code of the workflow: a page for your colleagues, or a tool,
needs only the database. The [operate example](https://github.com/ranvier-rs/ranvier/tree/next/examples/operate) is
such a tool, and the same is there [over HTTP](/guides/operators/). This is its list of what waits for a person:

```rust title="examples/operate/src/desk.rs" items="list"
/// Everything that waits for a person, one line for each.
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

It reads the executions in the order of their ids. The ones that have not ended are found quickly, however many
have. A list with a filter that also lets ended ones through reads all of them until it has enough.

| State | |
|---|---|
| `ready`, `running` | It goes on by itself |
| `waiting` | For the next attempt, a time, [a signal or another execution](/guides/larger/) |
| `held` | It waits for a decision |
| `paused` | Somebody has paused it. `client.resume(id)` lets it go on |
| `completed`, `failed`, `cancelled`, `closed` | It is over |

## Deciding

First find out what happened. If the bank did not answer, ask it about the idempotency key it got from
the step. Then say it:

| Decision | It means | Then |
|---|---|---|
| `Happened(value)` | It happened, and this is its result | The next step begins with the value |
| `DidNotHappen` | It did not happen | The same as after a refusal: what was done before is undone |
| `RunAgain` | Do it again | It is tried again |

For an undo, `DidNotHappen` leaves the step as it is, and the other undos go on.

This is a test of the [order example](/start/). The bank has not answered. Kim looks into it, and Lee agrees:

```rust title="examples/order/src/tests.rs" items="two_people_decide_when_the_bank_does_not_answer"
#[tokio::test]
async fn two_people_decide_when_the_bank_does_not_answer() {
    let shop = open();
    let (status, _) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 503);
    assert_eq!(shop.books(), [2, 1, 0, 0]);

    // Kim asks the bank about the key of the payment. It has the money, and Lee
    // agrees.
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

    // Whoever asks again gets the answer.
    let (status, body) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}
```

- A decision names the `revision` it was made on. If anything has happened since, it is refused with
  `ActError::Stale`: look again.
- A decision that could repeat an effect or leave one behind is applied only when **another person** approves
  it. Until then nothing changes. Only running a step again that may be repeated, or that the database has rolled
  back, needs nobody else.
- An automated tool (`Caller::agent`) can propose, but not approve.
- Every decision is in the journal, with its reason and who made it.
- `Action::Reject` turns a proposal down. Whoever made it takes it back the same way.

`Caller` is whom your application has authenticated: Ranvier believes the name. The same person must have the
same name wherever they come from, or they could approve what they have proposed.

### If the value was wrong

A value that a person gives is not checked when they give it: only the code of the workflow knows its type. If the next
step cannot read it, the execution waits again. Then decide `Happened` for the same step once more. This is possible
until something has used the value, also if it has the right type and is only wrong:

```rust title="examples/operate/src/tests.rs" items="a_value_of_the_wrong_type_is_given_again"
#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk {
        client, kim, lee, ..
    } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step wants a text.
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

## Ending one as it is

Some executions cannot be brought to an end. Nobody has the code of an old workflow any more, or the key of its values
is deleted, or an undo can never work, and somebody has put things right by hand. `Action::Close` ends such an
execution. It undoes nothing, needs another person's approval, and works without the code and the key:

```rust title="examples/operate/src/tests.rs" items="an_execution_that_no_code_goes_on_with"
/// The workflow is gone from the service, and one execution was forgotten.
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

Write into the reason what was done instead: it is all that is left to know. It can be closed only if it is `held` and
nothing else in it goes on. For an execution that has waited for it as a step, nobody knows whether that step has
happened, and it waits for a person in turn.

## Stopping one yourself

- `client.pause(id)`: no step begins any more. What is under way is finished and written down. A
  [stream](/guides/streams/) cannot be paused while somebody reads it.
- `client.cancel(id)`: what was done is undone. If a step is unknown, the execution waits for a decision about it
  first.

## Doing it again

An execution that has failed or was cancelled has undone what it did. When the reason is gone, start a new one with
the same input. The [payroll example](/guides/people/) does that when a month is open again:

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
    // Asked for twice, it is one change.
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

It begins with the first step, belongs to the same tenant, and says in the journal which one it does again, and the
first one says by which it was done again. With the same two ids it can be called again without harm. If the workflow
has a new version by now, its [upgrades](/guides/changing/) make the input what the new one takes.

One of these cannot be done again: where an answer came after everybody had given up on it, and says that an effect may
be there. `explain` does not offer it then. Look at what is there, and start a new one if that is right.

`restart` is for the application: it has the workflow and asks its `allow`. Whoever looks after the executions does the
same without the code with `Action::Restart { new_id }`, and whoever may use your page for them may do that for every
workflow. A tool can propose it. A workflow with a stream cannot be done again like this: nobody would take its items.

## Fewer questions

Every question is about a step whose effect cannot be found out by the program. There are fewer if

- the other side takes an idempotency key, and the step is `.repeatable()`;
- the step says `Failure::temporary` where it is certain that nothing happened, for example if there was no
  connection. The [alert example](/guides/database/) shows this for HTTP;
- the effect is in your own database. Then `step_tx` commits it together with the journal, and there is never a
  doubt.
