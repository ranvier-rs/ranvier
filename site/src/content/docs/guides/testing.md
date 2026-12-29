---
title: Testing
description: Let the process die in every place, answer for the people, and do not wait for three days
sidebar:
  order: 21
---

A workflow is an ordinary function in a test: start it in a `MemoryStore`, run a runner, look at the end. What is hard to
test is what happens in between: the process dies, somebody has to decide, three days pass. The feature `testing` is
for that:

```toml
[dev-dependencies]
ranvier = { version = "0.60", features = ["testing"] }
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

/// The application makes its runner in one place, and the tests use it too.
fn runner<S: Store>(client: &Client<S>, world: &World, pause: Duration) -> Runner<S, World> {
    let flows = Flows::new().with(trip(pause));
    Runner::new(client, world.clone(), flows)
}
```

`runner` works with any store. That is all a test needs from the application.

## The process dies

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

`Crashes` gives one crash after the other: none at first, then one before and one after each write of the runner, until
there is no write left. `crash.run` runs your code while a runner works. When its process dies, everything it was doing
is gone, and another one goes on.

Between two writes is where a step does what it does. So these are the places that matter: the seat is reserved, and
nobody has written that down.

- **What does not die is yours.** The store and what stands for the bank are made anew for each crash, outside of the
  runner.
- **Check what the others have**, not only how the execution ends. Two seats and one booking look fine in the journal.
- If the test fails, it prints the place:

  ```text
  the test failed with a crash before it wrote: succeeded reserve, began charge in t-1
  ```

If you say that a step is `.repeatable()` and it is not, this test finds out.

What it does not test: a step that does two things and dies between them. Make it two steps.

## Somebody has to decide

A step that must not be repeated waits for a person when its process dies. `to_the_end` waits for the end of an
execution and asks your test whenever a person would be asked. Do what that person would do, and look:

```rust title="examples/testing/src/tests.rs" items="look"
/// What a person does who has to decide: they look for the key where the step
/// has left it, and say what is there.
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

The [offer](/guides/stopped/#where-it-stands) names the step, whether it is about its undo, and the idempotency key.

A refusal is worth a test of its own. Wherever the process dies, nothing is left behind:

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

## Three days pass

The tests above do not take three days. When there is nothing to do but to wait for a time, `to_the_end` moves the clock
of the `MemoryStore` there. This is the same for `sleep`, for a [signal](/guides/larger/) that nobody gives, and for the
pause before another attempt.

- `store.skip(time)` moves the clock in a test that does not use `to_the_end`. Do it when the execution waits already:
  what begins to wait later waits from then on.
- `MemoryStore::new().at(milliseconds)` sets the date, for [schedules](/guides/schedules/).
- A step that sleeps or has a time limit by itself does not use this clock, but that of Tokio. For these there is
  `#[tokio::test(start_paused = true)]`.

## With a database

`Crashes` and `to_the_end` work with a `PgStore`, too, and steps with SQL need one. Open one with a prefix of its own
for each crash and drop its tables afterwards. Its clock is that of the database, so that days take days there: give
your workflow shorter pauses in such a test.
