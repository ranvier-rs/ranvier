---
translates: 8bce25ba1e19ce96abb48e8d50e7bdab04fda155
title: 시작하기
description: 여러 단계로 된 주문, 그리고 한 단계가 잘못되었을 때 일어나는 일
---

예제 하나를 따라가 봅니다. 재고에서 꺼내고, 결제하고, 보내고, 메일로 알리는 주문입니다. [rustup](https://rustup.rs)만
있으면 됩니다. 은행과 택배사는 메모리에 있는 목록입니다.

```sh
git clone -b next https://github.com/ranvier-rs/ranvier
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

같은 것을 한 번 더 보내 보세요. 답은 같고, 책은 한 번만 주문됩니다. `id`가 이 주문의 것이고, 이 주문이 한 일은 저널에
있기 때문입니다.

## 단계

단계는 async 함수입니다. 컨텍스트 `Cx`와 앞 단계의 결과를 받습니다. `Cx`로 애플리케이션이 쓰는 것(여기서는 `Shop`)에
닿습니다. 단계가 돌려준 값은 저널에 적히므로 `Serialize`와 `Deserialize`여야 합니다.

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

오류는 효과가 어떻게 되었는지를 말합니다. 다음에 할 일이 거기에 달려 있기 때문입니다.

| 오류 | 뜻 | 다음에 일어나는 일 |
|---|---|---|
| `Failure::refused` | 일어나지 않았고, 앞으로도 안 된다 | 앞에서 한 일을 되돌리고 실행은 실패로 끝난다 |
| `Failure::temporary`, `Failure::later` | 일어나지 않았지만 다음에는 될 수 있다 | 단계가 허락한 횟수만큼 다시 한다. 그래도 안 되면 거절로 본다 |
| `Failure::unknown` | 일어났을지도 모른다 | 사람이 정한다 |

panic과 시간 제한 초과는 `Failure::unknown`과 같습니다. 단계를 하던 중에 프로세스가 죽은 것도 그렇습니다.

두 번 해도 해가 없는 단계라면 `.repeatable()`을 붙입니다. 그러면 사람에게 물을 자리에서 다시 합니다. 위의 은행은
`cx.idempotency_key()`를 받는데, 몇 번째 시도이든 같은 값입니다. 은행이 같은 키로는 한 번만 결제한다고 약속하면 이
단계는 되풀이해도 됩니다.

## 되돌리기

되돌리는 함수는 단계가 받은 것과 돌려준 것을 받습니다.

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
        // Both at the same time. An order without a mail is still an order.
        .all("send", (parcel, mail.optional()))
        .step("sum-up", sum_up)
        .build()
}
```

- `retry`는 일시적인 실패에 대한 것입니다. 200 ms 간격으로 세 번까지 합니다.
- `timeout`은 시도 한 번의 시간 제한입니다.
- `all`은 여러 워크플로를 나란히 돌립니다. 모두 끝나면 결과를 튜플로 묶어 다음 단계를 시작합니다. `optional`인 것이
  거절되면 나머지는 그대로 가고, 그 결과는 `Err`입니다.
- 단계마다 앞 단계가 주는 것을 받는지 컴파일러가 확인합니다.

이름은 저널에 적힙니다. 돌고 있는 실행은 이름으로 자기 자리를 찾으므로, 그런 실행이 이미 시작한 단계의 이름은 바꾸지
마세요.

## 돌리기

단계는 `Runner`가 합니다. 같은 프로세스에서 실행을 시작하고 기다릴 때는 `runner.local()`을 씁니다.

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

`run`은 실행이 끝나면 답을 줍니다. 사람을 기다리거나(`Outcome::Held`) 누가 멈춰 두어서 저절로 이어 가지 않을 때도
답을 줍니다.

## 잘못되었을 때

매번 새 `id`로 이런 주문을 해 보세요.

| 주문 | 답 | 일어난 일 |
|---|---|---|
| `"card": "busy"` | 200 | 첫 시도 때 은행이 바빴다 |
| `"card": "declined"` | 422, `the card was declined` | 물건이 재고로 돌아갔다 |
| `"item": "piano"` | 422, `no carrier takes it` | 결제했던 돈을 돌려주었다 |
| `"card": "silent"` | 503, `we look into it and write to you` | 결제되었는지 아무도 모른다. 되돌리지도, 다시 하지도 않는다 |

마지막 주문은 사람을 기다립니다. 이어지는 이야기는 [실행이 멈췄을 때](/ko/guides/stopped/)에 있습니다.

워크플로가 더 할 수 있는 일은 [더 큰 워크플로](/ko/guides/larger/)에 있습니다. 고르기, 목록 돌기, 답 기다리기입니다.

[`ranvier new`](/ko/guides/terminal/#새-프로젝트)는 이 예제로 여러분의 프로젝트를 만듭니다.

이 예제는 `MemoryStore`를 쓰므로 끝나면 모두 잊습니다. 저널을 남기려면
[데이터베이스에 두는 실행](/ko/guides/database/)을 보세요.
