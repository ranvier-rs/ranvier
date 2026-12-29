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

## Where it stands

`client.explain(id)` gives an `Explanation`:

- `summary`: the state of the execution, the step, the reason, who started it, and the `revision`;
- `offers`: which decisions are possible for which step, whether another person has to approve them, and the
  idempotency key of the step;
- `awaited`: which steps wait for a signal, a time or another execution, and until when;
- `proposal`: what somebody has proposed already.

It can be serialized, so a page for your colleagues can show it as it is.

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

`Caller` is whom your application has authenticated: Ranvier believes the name. The same person must have the
same name wherever they come from, or they could approve what they have proposed.

## Stopping one yourself

- `client.pause(id)`: no step begins any more. What is under way is finished and written down. A
  [stream](/guides/streams/) cannot be paused while somebody reads it.
- `client.cancel(id)`: what was done is undone. If a step is unknown, the execution waits for a decision about it
  first.

## Fewer questions

Every question is about a step whose effect cannot be found out by the program. There are fewer if

- the other side takes an idempotency key, and the step is `.repeatable()`;
- the step says `Failure::temporary` where it is certain that nothing happened, for example if there was no
  connection. The [alert example](/guides/database/) shows this for HTTP;
- the effect is in your own database. Then `step_tx` commits it together with the journal, and there is never a
  doubt.
