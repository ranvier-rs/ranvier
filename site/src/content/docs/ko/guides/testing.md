---
translates: 28e245288ee75ebdacae065331a148e111614597
title: 시험하기
description: 모든 곳에서 프로세스를 죽여 보고, 사람 대신 답하고, 사흘을 기다리지 않습니다
sidebar:
  order: 20
---

시험에서 워크플로는 평범한 함수입니다. `MemoryStore`에서 시작하고, runner를 돌리고, 끝을 봅니다. 시험하기 어려운 것은 그 사이에 일어나는
일입니다. 프로세스가 죽고, 누가 정해야 하고, 사흘이 지납니다. feature `testing`이 그것을 위한 것입니다.

```toml
[dev-dependencies]
ranvier = { version = "0.60", features = ["testing"] }
```

예제는 여행을 예약합니다. 자리를 잡고, 카드로 결제하고, 사흘 뒤에 알림을 보냅니다.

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

`runner`는 어떤 저장소로도 됩니다. 시험이 애플리케이션에서 필요한 것은 이것뿐입니다.

## 프로세스가 죽는다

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

`Crashes`는 crash를 하나씩 줍니다. 처음에는 죽지 않고, 그다음에는 runner가 쓰는 것마다 그 앞에서 한 번, 뒤에서 한 번 죽으며, 더 쓸 것이
없을 때까지 갑니다. `crash.run`은 runner가 일하는 동안 여러분의 코드를 돌립니다. 그 프로세스가 죽으면 하던 일은 모두 사라지고 다른 것이
이어서 합니다.

단계가 하는 일은 두 번의 쓰기 사이에 있습니다. 그래서 중요한 곳이 여기입니다. 자리는 잡았는데 아무도 그것을 적지 않은 때입니다.

- **죽지 않는 것은 여러분의 몫입니다.** 저장소와, 은행을 대신하는 것은 crash마다 runner 밖에서 새로 만듭니다.
- **실행이 어떻게 끝났는지만 보지 말고 상대에게 무엇이 있는지 보세요.** 자리가 둘이고 예약이 하나여도 저널에서는 멀쩡해 보입니다.
- 시험이 실패하면 어디인지 나옵니다.

  ```text
  the test failed with a crash before it wrote: succeeded reserve, began charge in t-1
  ```

되풀이하면 안 되는 단계에 `.repeatable()`을 붙였다면 이 시험이 찾아냅니다.

찾지 못하는 것도 있습니다. 한 단계가 두 가지를 하다가 그 사이에 죽는 경우입니다. 단계 둘로 나누세요.

## 누가 정해야 한다

되풀이하면 안 되는 단계는 프로세스가 죽으면 사람을 기다립니다. `to_the_end`는 실행이 끝나기를 기다리다가, 사람에게 물을 자리마다 여러분의
시험에 묻습니다. 그 사람이 할 일을 하세요. 알아보는 것입니다.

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

[`Offer`](/ko/guides/stopped/#어디까지-갔는지)에는 단계와, 되돌리기에 대한 것인지와, idempotency key가 있습니다.

거절은 따로 시험할 만합니다. 프로세스가 어디에서 죽든 남는 것이 없어야 합니다.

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

## 사흘이 지난다

위의 시험은 사흘이 걸리지 않습니다. 시간을 기다리는 것 말고 할 일이 없으면 `to_the_end`가 `MemoryStore`의 시계를 그때로 옮깁니다.
`sleep`도, 아무도 주지 않는 [신호](/ko/guides/larger/)도, 다음 시도까지의 간격도 그렇습니다.

- `store.skip(time)`은 `to_the_end`를 쓰지 않는 시험에서 시계를 옮깁니다. 실행이 이미 기다리고 있을 때 부르세요. 나중에 기다리기 시작한
  것은 그때부터 기다립니다.
- `MemoryStore::new().at(milliseconds)`는 날짜를 정합니다. [일정](/ko/guides/schedules/)에 씁니다.
- 스스로 자거나 시간 한도를 두는 단계는 이 시계가 아니라 Tokio의 시계를 씁니다. 거기에는 `#[tokio::test(start_paused = true)]`가
  있습니다.

## 데이터베이스와 함께

`Crashes`와 `to_the_end`는 `PgStore`로도 되고, SQL을 쓰는 단계에는 그것이 필요합니다. crash마다 표 이름의 앞부분을 다르게 해서 열고,
끝나면 표를 지우세요. 시계가 데이터베이스의 것이므로 거기서는 사흘이 사흘입니다. 그런 시험에서는 워크플로에 더 짧은 시간을 주세요.
