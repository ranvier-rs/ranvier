# Ranvier

**Know how far a stopped workflow got, and act on it safely.**

Ranvier is a Rust library for business workflows of several steps: take an order from the stock, charge the card, hand it
to the carrier.

> **This branch is the next release, 0.60, while it is being written.** The published release is
> [0.59](https://github.com/ranvier-rs/ranvier/tree/v0.59.0); read its
> [Known Issues](https://github.com/ranvier-rs/ranvier/blob/main/KNOWN_ISSUES.md).

- **It writes down what happened.** Every result is in a journal before the next step begins. If the process dies, another
  one goes on from there.
- **It undoes what was done.** If a later step is refused, the steps before it are undone, the last one first.
- **It does not guess.** If nobody knows whether the card was charged, it is not charged again. The execution waits, says
  which step it is and what can be decided, and goes on when a person has decided.

The journal is in your PostgreSQL. There is no other server to run.

A step is an async function, and its error says what became of the effect:

```rust title="examples/order/src/main.rs" items="charge"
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

A workflow puts them together, and the compiler checks that each one gets what the one before it gives:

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

**[Getting started](https://ranvier.studio/start/)** goes through this example. The guides say how to
[decide about an execution that has stopped](https://ranvier.studio/guides/stopped/),
[keep the journal in your database](https://ranvier.studio/guides/database/),
[change what runs](https://ranvier.studio/guides/changing/),
[test that nothing is done twice](https://ranvier.studio/guides/testing/), and
[come from 0.59](https://ranvier.studio/guides/from-0-59/). They are there [in Korean](https://ranvier.studio/ko/) too.

| Crate | What it is |
|---|---|
| [`ranvier`](https://crates.io/crates/ranvier) | Workflows, their journal and what runs them |
| [`ranvier-http`](https://crates.io/crates/ranvier-http) | A thin HTTP server. It does not need `ranvier`, and you can use another one |
| [`ranvier-openapi`](https://crates.io/crates/ranvier-openapi) | OpenAPI 3.1 documents from its routes |
| [`ranvier-inspector`](https://crates.io/crates/ranvier-inspector) | The HTTP API for operators: look, and decide |
| [`ranvier-observe`](https://crates.io/crates/ranvier-observe) | Traces and metrics of executions, for OpenTelemetry and Prometheus |
| [`ranvier-audit`](https://crates.io/crates/ranvier-audit) | Who did what, in PostgreSQL, and proof that nobody has changed it since |
| [`ranvier-cli`](https://crates.io/crates/ranvier-cli) | The command `ranvier`: new projects, operations, workflow definitions |

[Studio](https://github.com/ranvier-rs/ranvier/tree/main/studio) is an application made with them: people look after the
executions of several services in a browser.

It needs Rust 1.94, and PostgreSQL 15 for a journal that outlives the process. The API changes between minor versions until
1.0. One person maintains it.

[Changes](https://github.com/ranvier-rs/ranvier/blob/main/CHANGELOG.md) ·
[Security](https://github.com/ranvier-rs/ranvier/blob/main/SECURITY.md) ·
[Contributing](https://github.com/ranvier-rs/ranvier/blob/main/CONTRIBUTING.md) ·
[Rules of behavior](https://github.com/ranvier-rs/ranvier/blob/main/docs/spec/README.md)

Licensed under [Apache-2.0](https://github.com/ranvier-rs/ranvier/blob/main/LICENSE-APACHE) or
[MIT](https://github.com/ranvier-rs/ranvier/blob/main/LICENSE-MIT), at your option.
