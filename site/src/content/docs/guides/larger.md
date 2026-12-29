---
title: Larger workflows
description: Choose a way, go through a list, wait for an answer, and start another workflow
sidebar:
  order: 3
---

The example is an order for the office. A large one waits for a manager, its items are packed side by side, and
another workflow ships the parcels.

```sh
cargo run -p example-fulfilment -- chair lamp        # nobody is asked
cargo run -p example-fulfilment -- chair lamp desk   # a manager agrees
cargo run -p example-fulfilment -- chair piano       # and no carrier takes it
```

The last one shows how it is undone:

```text
pack the chair
pack the piano
book a carrier
call the carrier off
unpack the chair
unpack the piano
Ended(Failed { step: "ship", cause: Refused, reason: "hand-over: no carrier takes a piano" })
```

This is the whole workflow. The parts are explained below.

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
        // As many lanes as there are items, two of them at the same time.
        .each("lines", 2, line)
        .child("ship", &shipping())
        .build()
}
```

## Choosing a way

`choose` goes on with one of several workflows. The first condition that holds for the value counts, and
`otherwise` is what is left. All of them take the same value and give the same type. One without a step, like
`as-it-is`, passes the value on.

The choice is in the journal. It is not made again, even if a new version of your program would decide
otherwise.

## A list

`each` runs a workflow for every item of a list, and the next step gets the list of the results in the same order.
The number is how many of them are at work at the same time; one that waits is not counted. If one is refused, the others
finish the step they are at, and all of them are undone. With `.optional()` only that one is undone, and its
result is an `Err`.

A list has at most 1,000 items, and all of them are in one journal. For more, start an execution for each of
them.

To run a fixed number of different workflows side by side, use `all`: see [Getting started](/start/).

## Waiting for an answer

A `Signal` is an answer from outside. Whoever waits and whoever answers use the same constant:

```rust title="examples/fulfilment/src/main.rs" items="APPROVAL answer"
/// Whoever waits and whoever answers use the same constant: it has the type of
/// the answer, and says who may give it.
const APPROVAL: Signal<bool> =
    Signal::new("approval").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));

/// Anybody but a manager gets `SignalError::Forbidden`.
async fn answer(
    client: &Client<MemoryStore>,
    who: Caller,
    order: &str,
    yes: bool,
) -> Result<(), SignalError> {
    client.by(who).signal(order, &APPROVAL, &yes).await
}
```

`wait_for` waits, here for a day at most. The next step gets the value it had before, and the answer, or `None`
if there was none in time:

```rust title="examples/fulfilment/src/main.rs" items="decide"
/// What an answer means, and what it means that there is none, is up to the
/// workflow.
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

- No process is busy while an execution waits, and none has to be running.
- The first answer counts. To send the same one again does no harm; another one is
  `SignalError::AlreadyAnswered`.
- An answer may come before the execution waits for it. One that comes too late is `SignalError::TooLate`.
- `allow` says who may give which answer. It gets the `Caller` of the client that sends it: see
  [Deciding](/guides/stopped/#deciding).
- If several lanes wait for the same signal, `signal_within(id, "lines/0", …)` says which one is meant.

## Waiting for a time

`sleep` waits for a time, as in the workflow below. The end of the time is written down when it begins. A new
process does not begin again, and a pause does not stop the clock.

## Another workflow

`child` starts an execution of another workflow and goes on with its result:

```rust title="examples/fulfilment/src/main.rs" items="shipping"
/// An execution of its own: another service could run it, and other workflows
/// can start it as well.
fn shipping() -> Workflow<Shop, Vec<String>, String> {
    Flow::new("shipping")
        .step("book", book)
        .undo(call_off)
        .sleep("until-it-is-there", Duration::from_secs(1))
        .step("hand-over", hand_over)
        .build()
}
```

It has a journal of its own, so another service can run it if both use the same tables, and several workflows can
start it. A `Runner` that starts it does not need to know it; one that is to run it does:

```rust title="examples/fulfilment/src/main.rs" items="runner"
fn runner(client: &Client<MemoryStore>, shop: Shop) -> Runner<MemoryStore, Shop> {
    let flows = Flows::new().with(fulfilment()).with(shipping());
    Runner::new(client, shop, flows)
}
```

| The other execution | The step that waits for it |
|---|---|
| is completed | has its result |
| fails or is cancelled | is refused. The other one has undone what it did, and now this one does |
| waits for a person | goes on waiting. `client.explain(id)` says in `awaited` which execution it is |

If an execution is cancelled, what it started is cancelled as well, and undone first.
