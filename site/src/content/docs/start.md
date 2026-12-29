---
title: Getting started
description: An order in several steps, and what becomes of it when one of them does not work
---

This page goes through an example: an order that is taken from the stock, charged, sent, and confirmed with a
mail. You need [rustup](https://rustup.rs) and nothing else; the bank and the carrier are lists in memory.

```sh
git clone -b next https://github.com/ranvier-rs/ranvier
cd ranvier
cargo run -p example-order
```

In another terminal, order a book:

```sh
curl localhost:3000/orders -H 'content-type: application/json' \
  -d '{"id": "o-1", "item": "book", "card": "1234", "email": "kim@example.com"}'
```

```json
{"parcel":"parcel with a book","mailed":true}
```

Send the same again. You get the same answer, and the book is ordered once: the `id` belongs to this order, and
what it did is in the journal.

## A step

A step is an async function. It gets the context `Cx`, which leads to what your application needs (here
`Shop`), and the result of the step before it. What it gives is written to the journal, so it has to be
`Serialize` and `Deserialize`.

```rust title="examples/order/src/main.rs" items="Order Paid charge"
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
struct Order {
    item: String,
    card: String,
    email: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Paid {
    order: Order,
    payment: String,
}

async fn charge(cx: Cx<Shop>, order: Order) -> Result<Paid, Failure> {
    match cx.pay(cx.idempotency_key(), &order.card).await {
        Bank::Paid(payment) => Ok(Paid { order, payment }),
        Bank::Declined => Err(Failure::refused("the card was declined")),
        Bank::Busy => Err(Failure::temporary("the bank is busy")),
        // Was it paid? The order waits for a person who asks the bank.
        Bank::NoAnswer => Err(Failure::unknown("the bank did not answer")),
    }
}
```

An error says what became of the effect, because that decides what happens next:

| Error | What it says | What happens next |
|---|---|---|
| `Failure::refused` | It did not happen, and will not | What was done before is undone, and the execution fails |
| `Failure::temporary`, `Failure::later` | It did not happen, but another time it may | It is tried again as often as the step allows. After that it is a refusal |
| `Failure::unknown` | It may have happened | A person decides |

A panic and a time limit that is over say the same as `Failure::unknown`. So does a process that dies during
the step.

If a step may be done twice without harm, say so with `.repeatable()`. Then it is tried again where otherwise a
person would be asked. The bank above gets `cx.idempotency_key()`, which is the same in every attempt: if your
bank promises to charge a key only once, the step is repeatable.

## Undoing

An undo gets what the step got and what it gave:

```rust title="examples/order/src/main.rs" items="put_back refund"
/// An undo gets what the step got and what it gave.
async fn put_back(cx: Cx<Shop>, order: Order, _: Order) -> Result<(), Failure> {
    cx.put_into_stock(&order.item);
    Ok(())
}

async fn refund(cx: Cx<Shop>, _: Order, paid: Paid) -> Result<(), Failure> {
    cx.pay_back(&paid.payment).await;
    Ok(())
}
```

## The workflow

```rust title="examples/order/src/main.rs" items="order"
fn order() -> Workflow<Shop, Order, Done> {
    let parcel = Flow::new("parcel").step("ship", ship).build();
    let mail = Flow::new("mail").step("thank", thank).build();
    Flow::new("order")
        .step("reserve", reserve)
        .undo(put_back)
        .step("charge", charge)
        .retry(Retry::attempts(3).every(Duration::from_millis(200)))
        .timeout(Duration::from_secs(10))
        .undo(refund)
        // Both at the same time. An order without a mail is still an order.
        .all("send", (parcel, mail.optional()))
        .step("sum-up", sum_up)
        .build()
}
```

- `retry` is about temporary failures: at most three attempts, with 200 ms between them.
- `timeout` is the time limit of one attempt.
- `all` runs workflows side by side. The next step begins when all are finished, with their results in a tuple.
  If an `optional` one is refused, the others go on, and its result is an `Err`.
- The compiler checks that every step takes what the one before it gives.

The names are in the journal. An execution that is under way finds its place by them, so do not rename a step
that such an execution has begun.

## Running it

A `Runner` does the steps. What starts an execution in the same process and waits for it is `runner.local()`:

```rust title="examples/order/src/main.rs" items="build create"
/// The runner does the steps, and the handlers start orders in it.
fn build(client: &Client<MemoryStore>, shop: Shop) -> (Runner<MemoryStore, Shop>, Arc<Api>) {
    let order = order();
    let runner = Runner::new(client, shop, Flows::new().with(order.clone()));
    let orders = runner.local();
    (runner, Arc::new(Api { orders, order }))
}

/// If the client goes away in the meantime, the order goes on.
async fn create(State(api): State<Api>, Json(new): Json<NewOrder>) -> Result<Json<Done>, Problem> {
    match api.orders.run(&api.order, &new.id, &new.order).await {
        Ok(Outcome::Ended(End::Completed(done))) => Ok(Json(done)),
        Ok(Outcome::Ended(End::Failed { reason, .. })) => Err(Problem::new(422, reason)),
        Ok(_) => Err(Problem::new(503, "we look into it and write to you")),
        Err(error @ (StartError::BadId | StartError::TooLarge)) => {
            Err(Problem::new(422, error.to_string()))
        }
        Err(error @ (StartError::InputDiffers | StartError::IdTaken)) => {
            Err(Problem::new(409, error.to_string()))
        }
        Err(error) => Err(Problem::new(503, error.to_string())),
    }
}
```

`run` gives the answer when the execution is over, or when it does not go on by itself because it waits for a
person (`Outcome::Held`) or was paused.

## When it does not work

With a new `id` each time, try these:

| Order | Answer | What happened |
|---|---|---|
| `"card": "busy"` | 200 | The bank was busy at the first attempt |
| `"card": "declined"` | 422, `the card was declined` | The item is back in the stock |
| `"item": "piano"` | 422, `no carrier takes it` | The card was charged, and the money was paid back |
| `"card": "silent"` | 503, `we look into it and write to you` | Nobody knows whether the card was charged. Nothing is undone, and nothing is done again |

The last one waits for a person: [When an execution stops](/guides/stopped/) goes on from here.

[Larger workflows](/guides/larger/) shows what else a workflow can do: choose, go through a list, wait for an answer.

The command [`ranvier new`](/guides/terminal/#a-new-project) makes a project of your own from this example.

This example forgets everything when it ends, because it uses `MemoryStore`. To keep the journal, see
[Executions in your database](/guides/database/).
