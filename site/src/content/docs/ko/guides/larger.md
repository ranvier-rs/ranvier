---
translates: 53f088824d6e62072b1e1db1d7041c7a9c9d69ad
title: 더 큰 워크플로
description: 길을 고르고, 목록을 돌고, 답을 기다리고, 다른 워크플로를 시작합니다
sidebar:
  order: 3
---

예제는 사무실의 주문입니다. 큰 주문은 관리자를 기다리고, 물건들은 나란히 포장하고, 보내는 일은 다른 워크플로가 합니다.

```sh
cargo run -p example-fulfilment -- chair lamp        # 아무에게도 묻지 않는다
cargo run -p example-fulfilment -- chair lamp desk   # 관리자가 동의한다
cargo run -p example-fulfilment -- chair piano       # 받아 주는 택배사가 없다
```

마지막 것에서는 어떻게 되돌리는지 보입니다.

```text
pack the chair
pack the piano
book a carrier
call the carrier off
unpack the chair
unpack the piano
Ended(Failed { step: "ship", cause: Refused, reason: "hand-over: no carrier takes a piano" })
```

워크플로는 이것이 전부입니다. 부분마다의 설명은 아래에 있습니다.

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

## 길 고르기

`choose`는 여러 워크플로 가운데 하나로 갑니다. 값에 처음으로 맞는 조건이 정하고, 남는 것은 `otherwise`로 갑니다. 모두 같은 값을
받아 같은 타입을 줍니다. `as-it-is`처럼 단계가 없는 것은 값을 그대로 넘깁니다.

고른 것은 저널에 있습니다. 새 버전의 프로그램이라면 다르게 고를 때에도 다시 고르지 않습니다.

## 목록

`each`는 목록의 항목마다 워크플로를 돌리고, 다음 단계는 결과의 목록을 같은 순서로 받습니다. 숫자는 동시에 일하는 것의
수입니다. 기다리는 것은 세지 않습니다. 하나가 거절되면 나머지는 하던 단계를 마치고, 모두 되돌립니다. `.optional()`을 붙이면 그
하나만 되돌리고, 그 결과는 `Err`입니다.

목록의 항목은 1,000개까지이고, 모두 저널 하나에 있습니다. 더 많으면 항목마다 실행을 하나씩 시작하세요.

정해진 수의 서로 다른 워크플로를 나란히 돌릴 때는 `all`을 씁니다. [시작하기](/ko/start/)에 있습니다.

## 답 기다리기

`Signal`은 밖에서 오는 답입니다. 기다리는 쪽과 답하는 쪽이 같은 상수를 씁니다.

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

`wait_for`는 기다립니다. 여기서는 하루까지입니다. 다음 단계는 앞의 값과 답을 받습니다. 때를 넘겼으면 답은 `None`입니다.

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

- 기다리는 동안 바쁜 프로세스가 없고, 떠 있는 프로세스가 없어도 됩니다.
- 처음 온 답이 답입니다. 같은 답을 다시 보내도 해가 없습니다. 다른 답이면 `SignalError::AlreadyAnswered`입니다.
- 실행이 아직 기다리지 않을 때 답이 와도 됩니다. 너무 늦게 오면 `SignalError::TooLate`입니다.
- 누가 어떤 답을 할 수 있는지는 `allow`가 정합니다. 보낸 client의 `Caller`를 받습니다.
  [정하기](/ko/guides/stopped/#정하기)를 보세요.
- 여러 갈래가 같은 신호를 기다리면 `signal_within(id, "lines/0", …)`로 어느 것인지 말합니다.

## 때 기다리기

`sleep`은 아래의 워크플로에서처럼 시간이 지나기를 기다립니다. 끝나는 시각을 시작할 때 적어 둡니다. 새 프로세스가 처음부터 다시
기다리지 않고, 실행을 멈춰 두어도 시계는 갑니다.

## 다른 워크플로

`child`는 다른 워크플로의 실행을 시작하고 그 결과로 이어 갑니다.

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

그 실행은 저널이 따로 있습니다. 그래서 같은 표를 쓰는 다른 서비스가 돌려도 되고, 여러 워크플로가 시작해도 됩니다. 시작하는
`Runner`는 그 워크플로를 몰라도 되고, 돌리는 쪽은 알아야 합니다.

```rust title="examples/fulfilment/src/main.rs" items="runner"
fn runner(client: &Client<MemoryStore>, shop: Shop) -> Runner<MemoryStore, Shop> {
    let flows = Flows::new().with(fulfilment()).with(shipping());
    Runner::new(client, shop, flows)
}
```

| 다른 실행이 | 기다리는 단계는 |
|---|---|
| 완료되었다 | 그 결과를 받는다 |
| 실패했거나 취소되었다 | 거절된다. 다른 실행은 한 일을 이미 되돌렸고, 이제 이쪽이 되돌린다 |
| 사람을 기다린다 | 계속 기다린다. 어느 실행인지는 `client.explain(id)`의 `awaited`에 있다 |

실행을 취소하면 그것이 시작한 실행도 취소하고, 그쪽을 먼저 되돌립니다.
