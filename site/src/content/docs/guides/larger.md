---
title: Branches, loops, signals, and child workflows
description: Choose a branch, process a list, wait for a signal or a timer, and start a child workflow
---

The example is an office supply order. A large order waits for a manager's approval, its items are packed in parallel,
and a child workflow ships the parcels.

```sh
cargo run -p example-fulfilment -- chair lamp        # no approval needed
cargo run -p example-fulfilment -- chair lamp desk   # a manager approves it
cargo run -p example-fulfilment -- chair piano       # no carrier accepts it
```

The last run shows how the order is undone:

```text
pack the chair
pack the piano
book a carrier
call the carrier off
unpack the chair
unpack the piano
Ended(Failed { step: "ship", cause: Refused, reason: "hand-over: no carrier takes a piano" })
```

This is the whole workflow. Each part is explained below.

```rust title="examples/fulfilment/src/main.rs" items="fulfilment"
fn fulfilment() -> Workflow<Shop, Order, String> {
    let ask = Flow::new("ask")
        .wait_for(&APPROVAL, DAY)
        .step("decide", decide)
        .build();
    let as_it_is = Flow::new("as-it-is").build();
    let line = Flow::new("line").step("pack", pack).undo(unpack).build();
    Flow::new("fulfilment")
        .choose(
            "approval",
            Choice::when(|order: &Order| order.price > 500, ask).otherwise(as_it_is),
        )
        .step("items", items)
        // One branch for each item, with at most two running at the same time.
        .each("lines", 2, line)
        .child("ship", &shipping())
        .build()
}
```

## Choosing a branch

`choose` continues with one of several workflows. The first condition that matches the value wins, and `otherwise`
takes everything else. All branches take the same input type and return the same output type. A branch without steps,
like `as-it-is`, passes the value on unchanged.

The choice is recorded in the journal. It is not made again, even if a new version of your program would choose
differently.

## Processing a list

`each` runs a workflow for every item of a list, and the next step receives the results as a list in the same order.
The number sets how many items run at the same time; an item that is waiting does not count. If one item is refused,
the others finish the step they are on, and then all of them are undone. With `.optional()`, only the refused item is
undone, and its result is an `Err`.

A list can have at most 1,000 items, and all of them are kept in one journal. For more, start a separate execution for
each item.

To run a fixed number of different workflows in parallel, use `all`: see [Getting started](/start/).

## Waiting for a signal

A `Signal` carries a value from outside, such as an approval, into an execution that waits for it. The workflow that
waits and the code that sends the signal use the same constant:

```rust title="examples/fulfilment/src/main.rs" items="APPROVAL answer"
/// The code that waits and the code that answers use the same constant. It defines
/// the type of the answer and who may give it.
const APPROVAL: Signal<bool> =
    Signal::new("approval").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));

/// Anyone who is not a manager gets `SignalError::Forbidden`.
async fn answer(
    client: &Client<MemoryStore>,
    who: Caller,
    order: &str,
    yes: bool,
) -> Result<(), SignalError> {
    client.by(who).signal(order, &APPROVAL, &yes).await
}
```

`wait_for` makes the workflow wait for the signal, here for one day at most. The next step receives the previous
value together with the signal's `Answer`, or `None` if no answer arrived in time:

```rust title="examples/fulfilment/src/main.rs" items="decide"
/// The workflow decides what an answer means, and what it means if there is none.
async fn decide(
    _: Cx<Shop>,
    (order, answer): (Order, Option<Answer<bool>>),
) -> Result<Order, Failure> {
    match answer {
        Some(answer) if answer.value => Ok(order),
        Some(answer) => {
            let who = answer.by.subject;
            Err(Failure::refused(format!("{who} does not want it")))
        }
        None => Err(Failure::refused("nobody answered within a day")),
    }
}
```

- While an execution waits, no process is busy with it, and no process has to be running.
- The first answer counts. Sending the same value again is harmless; a different value returns
  `SignalError::AlreadyAnswered`.
- An answer may arrive before the execution starts waiting for it. One that arrives too late returns
  `SignalError::TooLate`.
- `allow` decides who may send which answer. It receives the `Caller` of the client that sends it: see
  [Deciding about a held step](/guides/stopped/#deciding-about-a-held-step).
- If several lanes (the parallel runs of `each` or `all`) wait for the same signal, `signal_within(id, "lines/0", …)`
  names the lane: here the first item of `lines`.

## Waiting for a time

`sleep` waits for a period of time, as in the workflow below. The time it ends is recorded in the journal when the wait
begins. A new process does not start the wait over, and pausing the execution does not stop the clock.

## Starting a child workflow

`child` starts an execution of another workflow and continues with its result:

```rust title="examples/fulfilment/src/main.rs" items="shipping"
/// A separate execution: another service could run it, and other workflows can
/// start it as well.
fn shipping() -> Workflow<Shop, Vec<String>, String> {
    Flow::new("shipping")
        .step("book", book)
        .undo(call_off)
        .sleep("until-it-is-there", Duration::from_secs(1))
        .step("hand-over", hand_over)
        .build()
}
```

The child execution has its own journal, so another service can run it if both use the same tables, and several
workflows can start it. The `Runner` that starts it does not need to know the child workflow; the `Runner` that runs it
does:

```rust title="examples/fulfilment/src/main.rs" items="runner"
fn runner(client: &Client<MemoryStore>, shop: Shop) -> Runner<MemoryStore, Shop> {
    let flows = Flows::new().with(fulfilment()).with(shipping());
    Runner::new(client, shop, flows)
}
```

| Child execution | Step of the parent that waits for it |
|---|---|
| Completes | Receives its result |
| Fails or is cancelled | Is refused. The child has already undone its steps, and now the parent undoes its own |
| Waits for an operator | Keeps waiting. `client.explain(id)` shows in `awaited` which execution it waits for |

If a parent execution is cancelled, the child executions it started are cancelled too, and undone first.
