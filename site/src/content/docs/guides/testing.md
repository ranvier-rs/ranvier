---
title: Testing workflows
description: Crash the process at every point, answer for the operator, and skip waits instead of sitting through them
---

In a test, a workflow is like an ordinary function: start it in a `MemoryStore`, run a runner, and check the result.
What is hard to test is what happens in between: the process crashes, an operator has to decide, three days pass. The
`testing` feature is for these cases:

```toml
[dev-dependencies]
ranvier = { version = "0.61", features = ["testing"] }
```

The example books a trip. It reserves a seat, charges a card, and three days later sends a reminder:

```rust title="examples/testing/src/main.rs" items="trip runner"
fn trip(pause: Duration) -> Workflow<World, Trip, Trip> {
    Flow::new("trip")
        .step("reserve", reserve)
        .undo_repeatable(give_back)
        .step("charge", charge)
        .repeatable()
        .sleep("pause", pause)
        .step("remind", remind)
        .build()
}

/// The application creates its runner in one place, and the tests use the same one.
fn runner<S: Store>(client: &Client<S>, world: &World, pause: Duration) -> Runner<S, World> {
    let flows = Flows::new().with(trip(pause));
    Runner::new(client, world.clone(), flows)
}
```

`runner` works with any store. That is all a test needs from the application code.

## Testing crashes

```rust title="examples/testing/src/tests.rs" items="a_trip_is_booked_once_wherever_the_process_dies"
#[tokio::test]
async fn a_trip_is_booked_once_wherever_the_process_dies() {
    for mut crash in Crashes::new() {
        let world = World::default();
        let client = Client::new(MemoryStore::new());
        let end = crash
            .run(
                &client,
                |client| runner(client, &world, THREE_DAYS),
                async {
                    let trip = trip(THREE_DAYS);
                    client.start(&trip, "t-1", &order("visa")).await.unwrap();
                    let look = |offer: &Offer| look(&world.books(), "visa", offer);
                    to_the_end(&client, &trip, "t-1", look).await.unwrap()
                },
            )
            .await;
        let books = world.books();
        let seat = books.seats.first().cloned();
        let card = "visa".to_owned();
        assert_eq!(end, End::Completed(Trip { card, seat }));
        let counts = [&books.seats, &books.payments, &books.reminders].map(Vec::len);
        assert_eq!(counts, [1, 1, 1]);
    }
}
```

`Crashes` yields one crash after another: first a run with no crash, then a crash before and a crash after each write
of the runner, until every write is covered. `crash.run` runs your test code while a runner works. When the runner's
process crashes, everything it was doing is lost, and a new runner continues at once.

A step does its work between two writes. So those are the points that matter: the seat is reserved, but the journal
does not record it yet.

- **Create what survives the crash yourself.** Create the store and the fake bank again for each crash, outside the
  runner.
- **Check the state of the other systems**, not only how the execution ends. Two seats for one booking look fine in the
  journal.
- If the test fails, it prints where the crash happened:

  ```text
  the test failed with a crash before it wrote: succeeded reserve, began charge in t-1
  ```

If you mark a step as `.repeatable()` but it is not safe to run twice, this test catches it.

What it does not catch: a step that does two things and crashes between them. Split it into two steps.

## Testing operator decisions

When the process crashes during a step that must not be repeated, the step waits for an operator. `to_the_end` waits
until an execution ends, and calls your test code whenever an operator would be asked. Do what the operator would do,
and check what actually happened:

```rust title="examples/testing/src/tests.rs" items="look"
/// What an operator does to decide: they look for the key where the step left it,
/// and report what they find.
fn look(books: &Books, card: &str, offer: &Offer) -> Decision {
    let key = offer.idempotency_key.clone().expect("the step has begun");
    let (has_happened, seat) = match offer.step.as_deref() {
        Some("reserve") => (books.seats.contains(&key), key),
        Some("remind") => (books.reminders.contains(&key), books.seats[0].clone()),
        other => panic!("nobody has to look at {other:?}"),
    };
    match has_happened {
        true => Decision::Happened(serde_json::json!({"card": card, "seat": seat})),
        false => Decision::RunAgain,
    }
}
```

The [`Offer`](/guides/stopped/#inspecting-an-execution) contains the step, whether the decision is about its undo, and the
idempotency key.

A refused step deserves a test of its own. Wherever the process crashes, nothing may be left behind:

```rust title="examples/testing/src/tests.rs" items="a_stolen_card_costs_no_seat"
#[tokio::test]
async fn a_stolen_card_costs_no_seat() {
    for mut crash in Crashes::new() {
        let world = World::default();
        let client = Client::new(MemoryStore::new());
        let runner = |client: &Client<_>| runner(client, &world, THREE_DAYS);
        let scenario = async {
            let trip = trip(THREE_DAYS);
            client.start(&trip, "t-1", &order("stolen")).await.unwrap();
            let look = |offer: &Offer| look(&world.books(), "stolen", offer);
            to_the_end(&client, &trip, "t-1", look).await.unwrap()
        };
        let end = crash.run(&client, runner, scenario).await;
        assert!(matches!(end, End::Failed { .. }), "{end:?}");
        assert!(world.books().seats.is_empty());
    }
}
```

## Skipping waits

The tests above do not take three days. When there is nothing left to do but wait until a certain time, `to_the_end`
moves the clock of the `MemoryStore` forward to that time. This works for `sleep`, for a [signal](/guides/larger/) that
never arrives, and for the delay before a retry.

- `store.skip(time)` moves the clock forward in a test that does not use `to_the_end`. Call it once the execution is
  already waiting: a wait that starts later is counted from the new time.
- `MemoryStore::new().at(milliseconds)` sets the start date, for testing [schedules](/guides/schedules/).
- A step that sleeps in its own code, and the timeout of a step, use Tokio's clock instead of this one. For those, use
  `#[tokio::test(start_paused = true)]`.

## Testing with PostgreSQL

`Crashes` and `to_the_end` work with a `PgStore` too, and steps that run SQL need one. For each crash, open a `PgStore`
with its own table prefix, and drop its tables afterwards. A `PgStore` uses the database's clock, so a wait of three
days really takes three days: give your workflow shorter waits in such a test.
