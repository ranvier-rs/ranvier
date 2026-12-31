---
title: Getting started
description: Run a multi-step order, and see what happens when one of its steps fails
---

This page walks through an example: an order that reserves an item in stock, charges a card, ships the parcel, and
sends a confirmation email. All you need is [rustup](https://rustup.rs). The bank and the carrier are simulated in memory.

```sh
git clone https://github.com/ranvier-rs/ranvier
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

Send the same request again. You get the same response, and the book is ordered only once: the `id` identifies this
order, and its results are already in the journal.

## A step

A step is an async function. It receives the context `Cx`, which gives access to your application (here `Shop`), and
the result of the previous step. Its return value is saved to the journal, so the type has to implement `Serialize` and
`Deserialize`.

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
        // Was it paid? The order waits for an operator who asks the bank.
        Bank::NoAnswer => Err(Failure::unknown("the bank did not answer")),
    }
}
```

A payment is a side effect: it happens outside the journal, and Ranvier cannot see whether it did. The error you return
says so, and that decides what happens next:

| Error | Meaning | What happens next |
|---|---|---|
| `Failure::refused` | It did not happen, and trying again will not help | The completed steps are undone, and the execution fails |
| `Failure::temporary`, `Failure::later` | It did not happen, but it may work another time | The step is retried as often as its retry policy allows. After that, it counts as refused |
| `Failure::unknown` | It may have happened | The execution waits for an operator to decide |

A panic, a timeout, and a process that crashes during the step are all treated like `Failure::unknown`.

If a step is idempotent (safe to run more than once), mark it with `.repeatable()`. Ranvier then runs it again instead
of asking an operator. The bank above receives `cx.idempotency_key()`, which is the same in every attempt. If your bank
guarantees to charge only once per key, you can make the step repeatable.

## Undoing

An undo function receives the input of the step and its return value:

```rust title="examples/order/src/main.rs" items="put_back refund"
/// An undo receives the input of the step and its return value.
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
        // Both run in parallel. If the email fails, the order is still complete.
        .all("send", (parcel, mail.optional()))
        .step("sum-up", sum_up)
        .build()
}
```

- `retry` applies to temporary failures: at most three attempts, 200 ms apart.
- `timeout` is the time limit for a single attempt.
- `all` runs several workflows in parallel. The next step starts when all of them have finished, and receives their
  results as a tuple. If an `optional` one is refused, the others continue, and its result is an `Err`.
- The compiler checks that the input type of every step matches the output of the previous one.

Step names are saved to the journal. A running execution uses them to find where to continue, so do not rename a step
that a running execution has already started.

## Running it

A `Runner` executes the steps. To start an execution in the same process and wait for its result, use `runner.local()`:

```rust title="examples/order/src/main.rs" items="build create"
/// The runner executes the steps, and the handlers start orders in it.
fn build(client: &Client<MemoryStore>, shop: Shop) -> (Runner<MemoryStore, Shop>, Arc<Api>) {
    let order = order();
    let runner = Runner::new(client, shop, Flows::new().with(order.clone()));
    let orders = runner.local();
    (runner, Arc::new(Api { orders, order }))
}

/// If the client disconnects in the meantime, the order still continues.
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

`run` returns when the execution has ended. It also returns when the execution cannot continue on its own, because it
waits for an operator (`Outcome::Held`) or was paused.

## When a step fails

Try these orders, each with a new `id`:

| Order | Response | What happened |
|---|---|---|
| `"card": "busy"` | 200 | The bank was busy on the first attempt, and the retry succeeded |
| `"card": "declined"` | 422, `the card was declined` | The item was put back in stock |
| `"item": "piano"` | 422, `no carrier takes it` | The card was charged, and the payment was refunded |
| `"card": "silent"` | 503, `we look into it and write to you` | Nobody knows whether the card was charged. Nothing is undone, and nothing is retried |

The last order now waits for an operator. [Handling stopped executions](/guides/stopped/) continues from here.

[Branches, loops, signals, and child workflows](/guides/larger/) shows what else a workflow can do.

The command [`ranvier new`](/guides/terminal/#a-new-project) creates a project of your own from this example.

This example uses `MemoryStore`, so its journal is lost when the process exits. To keep the journal, see
[Storing executions in PostgreSQL](/guides/database/).
