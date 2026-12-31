---
translates: b41ab3d21b273ad470a90eab755fb7b359c26066
title: 워크플로 테스트하기
description: 모든 지점에서 프로세스를 크래시시켜 보고, 운영자 대신 답하고, 대기 시간을 기다리지 않고 건너뜁니다
---

테스트에서 워크플로는 일반 함수처럼 다룰 수 있습니다. `MemoryStore`에서 시작하고, 러너(`Runner`)를 돌리고, 결과를 확인하면 됩니다.
테스트하기 어려운 것은 그 사이에 일어나는 일입니다. 프로세스에 크래시가 나거나, 운영자가 결정해야 하거나, 사흘이 지나는 경우입니다.
Cargo feature `testing`이 이런 경우를 위한 것입니다.

```toml
[dev-dependencies]
ranvier = { version = "0.61", features = ["testing"] }
```

예제는 여행을 예약합니다. 좌석을 잡고, 카드로 결제하고, 사흘 뒤에 알림을 보냅니다.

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

`runner`는 어떤 저장소와도 함께 동작합니다. 테스트에 필요한 애플리케이션 코드는 이것뿐입니다.

## 크래시 테스트하기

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

`Crashes`는 크래시를 하나씩 차례로 만듭니다. 처음에는 크래시 없이 실행하고, 그다음부터는 러너의 쓰기마다 그 직전에 한 번, 직후에 한 번
크래시를 일으키며, 모든 쓰기를 거칠 때까지 반복합니다. `crash.run`은 러너가 일하는 동안 테스트 코드를 실행합니다. 러너의 프로세스에
크래시가 나면 하던 일은 모두 사라지고, 새 러너가 곧바로 이어서 실행합니다.

단계는 두 번의 쓰기 사이에서 일을 합니다. 그래서 중요한 것은 이 지점입니다. 좌석은 잡았지만 저널에는 아직 기록되지 않은 순간입니다.

- **크래시 뒤에도 남는 것은 직접 만드세요.** 저장소와 은행 역할을 하는 가짜 객체는 크래시마다 러너 밖에서 새로 만듭니다.
- **실행이 어떻게 끝났는지만 보지 말고 다른 시스템의 상태를 확인하세요.** 예약 하나에 좌석이 둘 잡혀도 저널에서는 멀쩡해 보입니다.
- 테스트가 실패하면 크래시가 일어난 지점이 출력됩니다.

  ```text
  the test failed with a crash before it wrote: succeeded reserve, began charge in t-1
  ```

두 번 실행하면 안 되는 단계에 `.repeatable()`을 붙였다면 이 테스트가 잡아냅니다.

잡지 못하는 경우도 있습니다. 한 단계가 두 가지 일을 하다가 그 사이에 크래시가 나는 경우입니다. 이런 단계는 둘로 나누세요.

## 운영자 결정 테스트하기

반복하면 안 되는 단계 도중에 프로세스에 크래시가 나면, 그 단계는 운영자를 기다립니다. `to_the_end`는 실행이 끝날 때까지 기다리면서,
운영자에게 물어야 할 때마다 테스트 코드를 호출합니다. 운영자가 할 일을 그대로 하세요. 실제로 무슨 일이 있었는지 확인하는 것입니다.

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

[`Offer`](/ko/guides/stopped/#실행-상태-확인하기)에는 단계, 되돌리기에 대한 결정인지 여부, 멱등성 키가 들어 있습니다.

거절된 단계는 따로 테스트할 만합니다. 프로세스가 어디에서 크래시가 나든 남는 것이 없어야 합니다.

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

## 대기 시간 건너뛰기

위의 테스트는 사흘이 걸리지 않습니다. 어떤 시각까지 기다리는 것 말고 할 일이 없으면, `to_the_end`가 `MemoryStore`의 시계를 그 시각으로
앞당기기 때문입니다. `sleep`, 끝내 오지 않는 [시그널](/ko/guides/larger/), 재시도 전의 대기 시간에 모두 적용됩니다.

- `to_the_end`를 쓰지 않는 테스트에서는 `store.skip(time)`으로 시계를 앞당깁니다. 실행이 이미 기다리고 있을 때 호출하세요. 나중에
  시작하는 대기는 앞당겨진 시각부터 계산됩니다.
- `MemoryStore::new().at(milliseconds)`는 시작 날짜를 정합니다. [스케줄](/ko/guides/schedules/)을 테스트할 때 씁니다.
- 단계의 코드 안에서 직접 sleep하는 경우와 단계의 타임아웃은 이 시계가 아니라 Tokio의 시계를 씁니다. 이런 경우에는
  `#[tokio::test(start_paused = true)]`를 쓰세요.

## PostgreSQL로 테스트하기

`Crashes`와 `to_the_end`는 `PgStore`에서도 동작하며, SQL을 실행하는 단계를 테스트하려면 `PgStore`가 필요합니다. 크래시마다 고유한
테이블 접두사로 `PgStore`를 열고, 끝나면 그 테이블을 삭제하세요. `PgStore`는 데이터베이스의 시계를 쓰므로 사흘을 기다리면 실제로 사흘이
걸립니다. 이런 테스트에서는 워크플로에 더 짧은 대기 시간을 주세요.
