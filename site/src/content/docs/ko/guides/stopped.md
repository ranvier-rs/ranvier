---
translates: a585731e112bebeb9e8c19b623cc5ac54ec00dd8
title: 실행이 멈췄을 때
description: 실행이 어디까지 갔는지 알아보고, 어떻게 할지 정합니다
sidebar:
  order: 1
---

저절로 이어 가면 해가 될 수 있을 때 실행은 멈춰서 사람을 기다립니다. 같은 일을 두 번 하거나, 일어나지 않았을지도 모르는
일을 되돌리게 되는 때입니다. 이때 상태는 `held`입니다. 까닭은 보통 이렇습니다.

- 단계의 효과가 있었는지 아무도 모른다. 단계가 `Failure::unknown`이라고 했거나, panic이 났거나, 시간이 넘었거나, 프로세스가
  죽었다.
- 되풀이해도 되는 단계가 답을 얻지 못한 채 시도를 다 썼다.
- 되돌리기가 되지 않았다.
- 같은 단계를 하다가 프로세스가 세 번 죽었다.

단계가 거절된 것은 아무것도 멈추지 않습니다. 앞에서 한 일을 되돌리고 실행은 `failed`로 끝납니다.

## 알림 받기

온종일 화면을 보고 있는 사람은 없습니다. `on_trouble`에 준 워크플로는 실행이 사람을 기다리기 시작하거나 실패할 때마다
시작됩니다. 이 워크플로는 실행과 상태와 까닭이 담긴 `Trouble`을 받아서 메시지를 보낼 수 있습니다.
[알림 예제](/ko/guides/database/)에서는 파일에 적습니다.

```rust title="examples/alert-delivery/src/main.rs" items="report operators"
/// Somebody has to hear of it another way than by the webhook that does not
/// work. Here that is the file.
async fn report(cx: Cx<App>, trouble: Trouble) -> std::result::Result<String, Failure> {
    let Trouble {
        execution, state, ..
    } = trouble;
    let reason = trouble.reason.unwrap_or_default();
    let alert = Alert {
        rule: "somebody has to look".into(),
        text: format!("{execution} is {state}: {reason}"),
    };
    write(cx, alert).await
}

/// It is started for every execution that fails or waits for a person.
fn operators() -> Workflow<App, Trouble, String> {
    Flow::new("operators").step("report", report).build()
}
```

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// A real one runs in every process of the service until that ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook does not hold up the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

저장소에 있는 모든 워크플로에 적용됩니다. 멈추거나 실패할 때마다 한 번이고, 사이에 프로세스가 죽어도 그렇습니다. 지금 이런
워크플로를 가진 runner가 없으면 나중에 합니다. 처음 붙이기 전에 있던 것은 알리지 않습니다. 메시지 자체를 보내지 못한 것은
아무에게도 알리지 않으니, 메시지가 잘 가는지 볼 다른 길을 두세요.

## 어디까지 갔는지

`client.explain(id)`는 `Explanation`을 줍니다.

- `summary`: 실행의 상태, 단계, 까닭, 누가 언제 시작했는지, 그리고 `revision`
- `steps`: 단계마다 어디까지 갔는지
- `offers`: 사람이 할 수 있는 일, 다른 사람의 승인이 필요한지, 단계의 idempotency key. `leads_to`에는 그다음에 실행이 어떤
  상태가 되고 어느 단계를 되돌리는지가 있습니다.
- `awaited`: 신호나 시각이나 다른 실행을 기다리는 단계와, 언제까지 기다리는지
- `proposal`: 누가 이미 제안한 것

`client.history(id)`는 일어난 일을 모두 줍니다. 일마다 시각과 사람과 까닭이 있고, 값은 없습니다.
`client.list(&filter)`는 상태, 워크플로, tenant 등으로 실행을 찾습니다. 따로 말하지 않으면 한 번에 50개입니다.

모두 직렬화할 수 있고, 워크플로의 코드가 없어도 됩니다. 동료가 볼 화면이나 도구에는 데이터베이스만 있으면 됩니다.
[operate 예제](https://github.com/ranvier-rs/ranvier/tree/next/examples/operate)가 그런 도구이고, 같은 것이
[HTTP로도](/ko/guides/operators/) 있습니다. 사람을 기다리는 것의 목록은 이렇게 만듭니다.

```rust title="examples/operate/src/desk.rs" items="list"
/// Everything that waits for a person, one line for each.
pub(crate) async fn list<S: Store>(client: &Client<S>, workflow: Option<&str>) -> Result<String> {
    let mut filter = Filter {
        workflow: workflow.map(ToOwned::to_owned),
        state: Some(Phase::Held),
        ..Filter::default()
    };
    let mut text = String::new();
    loop {
        let page = client.list(&filter).await?;
        for it in page.executions {
            let step = it.step.unwrap_or_default();
            let reason = it.reason.unwrap_or_default();
            writeln!(text, "{} {}: {step}: {reason}", it.workflow, it.id)?;
        }
        match page.next {
            Some(next) => filter.after = next,
            None => return Ok(text),
        }
    }
}
```

실행은 id 순서로 읽습니다. 끝난 것이 아무리 많아도 끝나지 않은 것은 빨리 찾습니다. 끝난 것도 통과하는 필터로 찾으면 필요한
만큼 모일 때까지 모두 읽습니다.

| 상태 | |
|---|---|
| `ready`, `running` | 저절로 이어 간다 |
| `waiting` | 다음 시도, 시각, [신호나 다른 실행](/ko/guides/larger/)을 기다린다 |
| `held` | 사람의 결정을 기다린다 |
| `paused` | 누가 멈춰 두었다. `client.resume(id)`로 이어 간다 |
| `completed`, `failed`, `cancelled`, `closed` | 끝났다 |

## 정하기

먼저 무슨 일이 있었는지 알아봅니다. 은행이 답하지 않았다면 단계가 준 idempotency key로 은행에 물어보세요. 그다음에 알아낸
것을 말합니다.

| 결정 | 뜻 | 그다음 |
|---|---|---|
| `Happened(value)` | 일어났고, 결과는 이것이다 | 다음 단계가 이 값으로 시작한다 |
| `DidNotHappen` | 일어나지 않았다 | 거절된 것과 같다. 앞에서 한 일을 되돌린다 |
| `RunAgain` | 다시 하라 | 한 번 더 시도한다 |

되돌리기에 대한 것이면 `DidNotHappen`은 그 단계를 그대로 두고 나머지를 마저 되돌립니다.

[주문 예제](/ko/start/)의 시험입니다. 은행이 답하지 않았습니다. Kim이 알아보고 Lee가 동의합니다.

```rust title="examples/order/src/tests.rs" items="two_people_decide_when_the_bank_does_not_answer"
#[tokio::test]
async fn two_people_decide_when_the_bank_does_not_answer() {
    let shop = open();
    let (status, _) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 503);
    assert_eq!(shop.books(), [2, 1, 0, 0]);

    // Kim asks the bank about the key of the payment. It has the money, and Lee
    // agrees.
    let kim = shop.client.by(Caller::new("kim"));
    let explained = kim.explain("o-1").await.unwrap();
    assert_eq!(explained.summary.step.as_deref(), Some("charge"));
    let payment = explained.offers[0].idempotency_key.clone().unwrap();
    assert!(shop.shop.books().payments.contains(&payment));
    let paid = serde_json::json!({
        "order": {"item": "book", "card": "silent", "email": "kim@example.com"},
        "payment": payment,
    });
    let action = Action::Settle {
        step: "charge".into(),
        decision: Decision::Happened(paid),
    };
    let revision = explained.summary.revision;
    let acted = kim.act("o-1", revision, action, "the bank has it").await;
    let Ok(Acted::Proposed { revision, .. }) = acted else {
        panic!("{acted:?}");
    };
    let lee = shop.client.by(Caller::new("lee"));
    let acted = lee.act("o-1", revision, Action::Approve, "").await;
    assert!(matches!(acted, Ok(Acted::Applied { .. })), "{acted:?}");

    // Whoever asks again gets the answer.
    let (status, body) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}
```

- 결정에는 무엇을 보고 정했는지가 `revision`으로 들어갑니다. 그 뒤에 일어난 일이 있으면 `ActError::Stale`로 거절합니다. 다시
  보고 정하세요.
- 효과를 되풀이하거나 남겨 둘 수 있는 결정은 **다른 사람**이 승인해야 적용됩니다. 그때까지는 아무것도 바뀌지 않습니다.
  되풀이해도 되는 단계나 데이터베이스가 없던 일로 한 단계를 다시 하는 것만 혼자 정할 수 있습니다.
- 자동화된 도구(`Caller::agent`)는 제안할 수 있고 승인할 수 없습니다.
- 결정은 까닭과 사람과 함께 저널에 남습니다.
- `Action::Reject`는 제안을 거절합니다. 제안한 사람이 거두어들일 때도 이것을 씁니다.

`Caller`는 애플리케이션이 확인한 사람입니다. Ranvier는 그 이름을 믿습니다. 어디로 들어오든 같은 사람은 이름이 같아야 합니다.
그렇지 않으면 자기가 제안한 것을 자기가 승인할 수 있습니다.

### 값이 틀렸다면

사람이 준 값은 받을 때 검사하지 않습니다. 값의 타입은 워크플로의 코드만 알기 때문입니다. 다음 단계가 읽지 못하면 실행은 다시
멈춥니다. 그러면 같은 단계에 `Happened`를 한 번 더 정하세요. 그 값을 아직 아무것도 쓰지 않았다면, 타입은 맞고 내용만 틀린
것도 이렇게 고칩니다.

```rust title="examples/operate/src/tests.rs" items="a_value_of_the_wrong_type_is_given_again"
#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk {
        client, kim, lee, ..
    } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step wants a text.
    act(&kim, "r-1", &pay("7"), "the bank has it")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    client.wait(&refund(), "r-1").await.unwrap();
    let text = list(&kim, Some("refund")).await.unwrap();
    let why = "this build cannot read a value the step needs";
    assert_eq!(text, format!("refund r-1: tell: {why}\n"));

    act(&kim, "r-1", &pay(r#""p-7""#), "with quotes")
        .await
        .unwrap();
    act(&lee, "r-1", APPROVE, "").await.unwrap();
    let end = client.wait(&refund(), "r-1").await.unwrap();
    let told = "we have sent it back: p-7".to_owned();
    assert_eq!(end, Outcome::Ended(End::Completed(told)));
}
```

## 있는 그대로 끝내기

끝까지 갈 수 없는 실행도 있습니다. 옛 워크플로의 코드가 이제 없거나, 값의 열쇠가 지워졌거나, 되돌리기가 앞으로도 되지 않아서
누가 손으로 바로잡은 경우입니다. `Action::Close`가 이런 실행을 끝냅니다. 아무것도 되돌리지 않고, 다른 사람의 승인이 필요하며,
코드와 열쇠가 없어도 됩니다.

```rust title="examples/operate/src/tests.rs" items="an_execution_that_no_code_goes_on_with"
/// The workflow is gone from the service, and one execution was forgotten.
#[tokio::test(start_paused = true)]
async fn an_execution_that_no_code_goes_on_with() {
    let client = Client::new(MemoryStore::new());
    let old = Flow::<(), u32, _, _, _>::new("refund").step("mail", async |_, it| Ok(it));
    let old = old.build();
    client.start(&old, "r-0", &30).await.unwrap();
    let flows = Flows::new().with(refund());
    tokio::spawn(Runner::new(&client, (), flows).run(pending()));
    tokio::time::sleep(Duration::from_secs(120)).await;
    let kim = client.by(Caller::new("kim"));
    assert!(list(&kim, None).await.unwrap().starts_with("refund r-0"));

    let close = r#""close""#;
    let said = act(&kim, "r-0", close, "paid by hand").await.unwrap();
    assert_eq!(said, "somebody else has to approve it");
    let lee = client.by(Caller::new("lee"));
    act(&lee, "r-0", APPROVE, "").await.unwrap();
    assert_eq!(list(&kim, None).await.unwrap(), "");
    let end = client.wait(&old, "r-0").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Closed { .. })));
}
```

대신 무엇을 했는지 까닭에 적으세요. 나중에 알 수 있는 것은 그것뿐입니다. `held`이고 그 안에서 도는 것이 없을 때만 닫을 수
있습니다. 이 실행을 단계로 기다리던 다른 실행은 그 단계가 일어났는지 알 수 없으므로, 이번에는 그쪽이 사람을 기다립니다.

## 직접 멈추기

- `client.pause(id)`: 새 단계를 시작하지 않습니다. 하던 단계는 마치고 적습니다. 누가 읽고 있는 [스트림](/ko/guides/streams/)은
  멈춰 둘 수 없습니다.
- `client.cancel(id)`: 한 일을 되돌립니다. 어떻게 되었는지 모르는 단계가 있으면 먼저 그것에 대한 결정을 기다립니다.

## 다시 하기

실패하거나 취소된 실행은 한 일을 이미 되돌렸습니다. 까닭이 없어지면 같은 입력으로 새 실행을 시작하세요.
[급여 예제](/ko/guides/people/)는 닫힌 달이 다시 열리면 그렇게 합니다.

```rust title="examples/payroll/src/tests.rs" items="what_the_month_refuses_is_done_again"
#[tokio::test]
async fn what_the_month_refuses_is_done_again() {
    let client = Client::new(store(old()));
    let payroll = Payroll::default();
    payroll.month().is_closed = true;
    let running = run(&client, &payroll);
    let kim = client.by(hr("kim", "red"));
    let workflow = change_salary();
    kim.start(&workflow, "lee-1", &raise()).await.unwrap();
    let end = kim.wait(&workflow, "lee-1").await.unwrap();
    assert!(matches!(end, Outcome::Ended(End::Failed { .. })), "{end:?}");
    payroll.month().is_closed = false;
    // Asked for twice, it is one change.
    for _ in 0..2 {
        kim.restart(&workflow, "lee-1", "lee-2").await.unwrap();
    }
    let end = kim.wait(&workflow, "lee-2").await;
    assert_eq!(end, Ok(Outcome::Ended(End::Completed(None))));
    assert_eq!(payroll.month().salaries["lee"], 4200);
    assert_eq!(clean_up(&client).await.unwrap(), 0);
    running.ends().await;
}
```

첫 단계부터 시작하고, 같은 tenant에 속합니다. 저널에는 어느 실행을 다시 한 것인지, 앞의 실행에는 어느 것으로 다시 했는지가
남습니다. 같은 두 id로 다시 불러도 해가 없습니다. 그사이 워크플로의 버전이 올랐으면 [버전을 올리는 함수](/ko/guides/changing/)가
입력을 새 버전에 맞게 바꿉니다.

이렇게 다시 할 수 없는 것이 하나 있습니다. 모두가 포기한 뒤에 답이 와서 효과가 남아 있을 수 있다고 말하는 실행입니다. 그때는
`explain`이 이것을 내놓지 않습니다. 무엇이 있는지 보고, 괜찮으면 새로 시작하세요.

`restart`는 애플리케이션을 위한 것입니다. 워크플로가 있고, 그 `allow`에 묻습니다. 운영하는 사람은 코드 없이
`Action::Restart { new_id }`로 같은 일을 합니다. 운영 화면을 쓸 수 있는 사람은 모든 워크플로에 이것을 할 수 있습니다. 도구는
제안할 수 있습니다. 스트림이 있는 워크플로는 이렇게 다시 할 수 없습니다. 항목을 받을 사람이 없기 때문입니다.

## 물을 일 줄이기

사람에게 묻는 것은 효과를 프로그램이 알아낼 수 없는 단계입니다. 이렇게 하면 줄어듭니다.

- 상대가 idempotency key를 받고, 단계가 `.repeatable()`이다.
- 아무 일도 없었던 것이 분명한 곳에서 `Failure::temporary`라고 한다. 연결이 되지 않은 때가 그렇다. HTTP에서 어떻게 하는지는
  [알림 예제](/ko/guides/database/)에 있다.
- 효과가 여러분의 데이터베이스에 있다. 그러면 `step_tx`가 저널과 함께 확정하므로 모르는 일이 생기지 않는다.
