---
translates: 6e6d98a239249915acdcdebc8af07c0a35520b3e
title: 시작하기
description: 여러 단계로 이루어진 주문을 실행하고, 한 단계가 실패하면 어떻게 되는지 확인합니다
---

재고를 확보하고, 카드로 결제하고, 상품을 발송하고, 확인 이메일을 보내는 주문 예제를 따라가 봅니다.
[rustup](https://rustup.rs)만 설치되어 있으면 됩니다. 은행과 택배사는 메모리 안에서 흉내만 냅니다.

```sh
git clone https://github.com/ranvier-rs/ranvier
cd ranvier
cargo run -p example-order
```

다른 터미널에서 책을 주문합니다.

```sh
curl localhost:3000/orders -H 'content-type: application/json' \
  -d '{"id": "o-1", "item": "book", "card": "1234", "email": "kim@example.com"}'
```

```json
{"parcel":"parcel with a book","mailed":true}
```

같은 요청을 한 번 더 보내 보세요. 같은 응답이 돌아오고, 책은 한 번만 주문됩니다. `id`가 이 주문을 식별하고, 주문의 결과가 이미
저널에 있기 때문입니다.

## 단계

단계는 async 함수입니다. 컨텍스트 `Cx`와 앞 단계의 결과를 인자로 받습니다. `Cx`를 통해 애플리케이션(여기서는 `Shop`)에
접근합니다. 반환값은 저널에 저장되므로 그 타입은 `Serialize`와 `Deserialize`를 구현해야 합니다.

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

결제는 부수 효과입니다. 저널 밖에서 일어나는 일이라서 Ranvier는 결제가 됐는지 직접 알 수 없습니다. 그래서 단계가 반환하는 오류로
알려 주어야 하고, 그에 따라 다음 동작이 정해집니다.

| 오류 | 의미 | 다음 동작 |
|---|---|---|
| `Failure::refused` | 일어나지 않았고, 다시 시도해도 소용없습니다 | 완료한 단계를 되돌리고 실행이 실패로 끝납니다 |
| `Failure::temporary`, `Failure::later` | 일어나지 않았지만, 다음에는 성공할 수 있습니다 | 단계에 설정한 횟수만큼 재시도합니다. 그래도 안 되면 거절로 처리합니다 |
| `Failure::unknown` | 일어났을 수도 있습니다 | 운영자가 결정할 때까지 실행을 보류합니다 |

panic이나 타임아웃이 발생하거나 단계를 실행하던 프로세스가 죽은 경우도 `Failure::unknown`과 똑같이 처리합니다.

멱등한(여러 번 실행해도 결과가 같은) 단계에는 `.repeatable()`을 붙이세요. 그러면 운영자에게 묻지 않고 단계를 다시 실행합니다. 위
예제의 은행은 `cx.idempotency_key()`를 받는데, 이 키는 몇 번째 시도이든 같습니다. 은행이 같은 키로는 한 번만 결제한다고
보장한다면 이 단계에 `.repeatable()`을 붙여도 됩니다.

## 되돌리기

되돌리기 함수는 단계의 입력값과 반환값을 인자로 받습니다.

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

## 워크플로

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

- `retry`는 일시적인 실패에 적용됩니다. 200 ms 간격으로 최대 세 번 시도합니다.
- `timeout`은 시도 한 번의 시간 제한입니다.
- `all`은 여러 워크플로를 병렬로 실행합니다. 모두 끝나면 결과를 튜플로 묶어 다음 단계에 넘깁니다. `optional`로 표시한 워크플로가
  거절되면 나머지는 계속 진행하고, 그 자리의 결과는 `Err`가 됩니다.
- 각 단계의 입력 타입이 앞 단계의 출력 타입과 맞는지 컴파일러가 검사합니다.

단계 이름은 저널에 저장됩니다. 진행 중인 실행은 이 이름으로 이어서 진행할 위치를 찾습니다. 그러므로 진행 중인 실행이 이미 시작한
단계의 이름은 바꾸지 마세요.

## 실행하기

단계는 `Runner`(러너)가 실행합니다. 같은 프로세스에서 실행을 시작하고 결과를 기다리려면 `runner.local()`을 사용합니다.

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

`run`은 실행이 끝나면 결과를 반환합니다. 운영자를 기다리거나(`Outcome::Held`) 일시 정지되어 스스로 진행할 수 없을 때도 반환합니다.

## 단계가 실패할 때

매번 새 `id`를 써서 다음과 같이 주문해 보세요.

| 주문 | 응답 | 일어난 일 |
|---|---|---|
| `"card": "busy"` | 200 | 첫 시도 때 은행이 바빴고, 재시도해서 성공했습니다 |
| `"card": "declined"` | 422, `the card was declined` | 상품을 재고로 되돌렸습니다 |
| `"item": "piano"` | 422, `no carrier takes it` | 카드로 결제한 뒤 환불했습니다 |
| `"card": "silent"` | 503, `we look into it and write to you` | 결제됐는지 아무도 모릅니다. 되돌리지도, 재시도하지도 않습니다 |

마지막 주문은 이제 운영자를 기다립니다. 이어지는 내용은 [멈춘 실행 처리하기](/ko/guides/stopped/)에서 다룹니다.

워크플로로 할 수 있는 다른 일은 [분기, 반복, 시그널, 하위 워크플로](/ko/guides/larger/)에서 소개합니다.

[`ranvier new`](/ko/guides/terminal/#새-프로젝트) 명령을 쓰면 이 예제를 바탕으로 새 프로젝트를 만들 수 있습니다.

이 예제는 `MemoryStore`를 쓰므로 프로세스가 끝나면 저널도 사라집니다. 저널을 보존하려면
[PostgreSQL에 실행 저장하기](/ko/guides/database/)를 참고하세요.
