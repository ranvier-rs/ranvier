---
translates: 72658b3ee83a4d1916c6d459a00fc5c078b8f39e
title: 분기, 반복, 시그널, 하위 워크플로
description: 분기를 고르고, 목록을 처리하고, 시그널이나 타이머를 기다리고, 하위 워크플로를 시작합니다
---

예제는 사무용품 주문입니다. 금액이 큰 주문은 관리자의 승인을 기다리고, 품목들은 병렬로 포장하며, 배송은 하위
워크플로가 맡습니다.

```sh
cargo run -p example-fulfilment -- chair lamp        # 승인이 필요 없음
cargo run -p example-fulfilment -- chair lamp desk   # 관리자가 승인함
cargo run -p example-fulfilment -- chair piano       # 맡아 주는 택배사가 없음
```

마지막 실행에서는 주문을 어떻게 되돌리는지 볼 수 있습니다.

```text
pack the chair
pack the piano
book a carrier
call the carrier off
unpack the chair
unpack the piano
Ended(Failed { step: "ship", cause: Refused, reason: "hand-over: no carrier takes a piano" })
```

워크플로 전체는 이것뿐입니다. 각 부분은 아래에서 설명합니다.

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

## 분기 고르기

`choose`는 여러 워크플로 가운데 하나로 이어 갑니다. 값에 처음으로 맞는 조건의 분기가 선택되고, 나머지는 모두
`otherwise`로 갑니다. 모든 분기는 같은 타입의 입력을 받아 같은 타입의 값을 반환합니다. `as-it-is`처럼 단계가 없는
분기는 값을 그대로 넘깁니다.

어느 분기를 골랐는지는 저널에 기록됩니다. 프로그램의 새 버전이 다르게 고를 상황이어도 다시 고르지 않습니다.

## 목록 처리하기

`each`는 목록의 항목마다 워크플로를 실행하고, 다음 단계는 결과를 같은 순서의 목록으로 받습니다. 숫자는 동시에 실행할
항목의 수이며, 기다리는 중인 항목은 세지 않습니다. 항목 하나가 거절되면 나머지 항목은 진행 중인 단계를 마치고, 그다음
모두 되돌립니다. `.optional()`을 붙이면 거절된 항목만 되돌리고, 그 결과는 `Err`가 됩니다.

목록의 항목은 1,000개까지이며, 모두 저널 하나에 들어갑니다. 그보다 많다면 항목마다 실행을 따로 시작하세요.

정해진 수의 서로 다른 워크플로를 병렬로 실행할 때는 `all`을 씁니다. [시작하기](/ko/start/)를 참고하세요.

## 시그널 기다리기

`Signal`은 승인 같은 외부의 값을, 그 값을 기다리는 실행에 전달합니다. 기다리는 워크플로와 시그널을 보내는 코드가 같은
상수를 씁니다.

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

`wait_for`는 시그널이 올 때까지 워크플로를 기다리게 합니다. 여기서는 최대 하루입니다. 다음 단계는 앞 단계의 값과 시그널의
`Answer`를 함께 받고, 제시간에 응답이 오지 않았으면 `Answer` 대신 `None`을 받습니다.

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

- 실행이 기다리는 동안에는 그 실행을 붙잡고 있는 프로세스가 없고, 실행 중인 프로세스가 없어도 됩니다.
- 처음 온 응답이 유효합니다. 같은 값을 다시 보내도 문제가 없고, 다른 값을 보내면 `SignalError::AlreadyAnswered`가
  반환됩니다.
- 실행이 기다리기 전에 응답이 먼저 와도 됩니다. 너무 늦게 온 응답에는 `SignalError::TooLate`가 반환됩니다.
- 누가 어떤 응답을 보낼 수 있는지는 `allow`가 정합니다. `allow`는 시그널을 보낸 클라이언트의 `Caller`를 받습니다.
  [보류된 단계 결정하기](/ko/guides/stopped/#보류된-단계-결정하기)를 참고하세요.
- 여러 레인(`each`나 `all`이 병렬로 실행하는 갈래)이 같은 시그널을 기다리면, `signal_within(id, "lines/0", …)`로
  레인을 지정합니다. 여기서는 `lines`의 첫 번째 항목입니다.

## 시간 기다리기

`sleep`은 아래 워크플로에서처럼 정해진 시간 동안 기다립니다. 기다림이 끝나는 시각은 기다리기 시작할 때 저널에
기록됩니다. 새 프로세스가 처음부터 다시 기다리지 않으며, 실행을 일시 정지해도 시간은 흐릅니다.

## 하위 워크플로 시작하기

`child`는 다른 워크플로의 실행을 시작하고, 그 결과를 받아 이어 갑니다.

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

하위 실행에는 저널이 따로 있습니다. 그래서 같은 테이블을 쓰는 다른 서비스가 실행할 수도 있고, 여러 워크플로가 시작할
수도 있습니다. 하위 실행을 시작하는 `Runner`는 그 워크플로를 몰라도 되지만, 실제로 실행하는 `Runner`는 알아야 합니다.

```rust title="examples/fulfilment/src/main.rs" items="runner"
fn runner(client: &Client<MemoryStore>, shop: Shop) -> Runner<MemoryStore, Shop> {
    let flows = Flows::new().with(fulfilment()).with(shipping());
    Runner::new(client, shop, flows)
}
```

| 하위 실행 | 그 실행을 기다리는 상위 실행의 단계 |
|---|---|
| 완료됩니다 | 그 결과를 받습니다 |
| 실패하거나 취소됩니다 | 거절됩니다. 하위 실행은 이미 단계들을 되돌렸고, 이제 상위 실행이 자기 단계들을 되돌립니다 |
| 운영자를 기다립니다 | 계속 기다립니다. 어느 실행을 기다리는지는 `client.explain(id)`의 `awaited`에 나옵니다 |

상위 실행을 취소하면 그 실행이 시작한 하위 실행도 취소되며, 하위 실행을 먼저 되돌립니다.
