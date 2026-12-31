---
translates: be7e24c5bd77db2e41ee298904446889897b6faf
title: 멈춘 실행 처리하기
description: 실행이 어디까지 진행됐는지 확인하고, 보류된 단계를 결정하고, 실행을 닫거나 취소하거나 다시 시작합니다
---

스스로 계속 진행하면 해가 될 수 있을 때 실행은 멈추고 운영자를 기다립니다. 부수 효과를 두 번 일으키거나, 일어나지
않았을 수도 있는 부수 효과를 되돌리게 되는 경우입니다. 부수 효과란 카드 결제나 이메일 발송처럼 단계가 저널 밖에서
하는 일을 말합니다. 이때 실행은 `held`(보류됨) 상태가 됩니다. 흔한 원인은 다음과 같습니다.

- 두 번 실행하면 안 되는 단계의 부수 효과가 일어났는지 알 수 없습니다. 단계가 `Failure::unknown`을 반환했거나,
  패닉이 났거나, 시간 제한을 넘겼거나, 프로세스가 비정상 종료된 경우입니다.
- 재시도할 수 있는 단계가 결과를 얻지 못한 채 시도 횟수를 모두 썼습니다.
- 되돌리기(보상, compensation)가 실패했습니다.
- 같은 단계를 실행하는 동안 프로세스가 세 번 비정상 종료되었습니다.

`Failure::refused`를 반환한 단계는 실행을 보류하지 않습니다. 그 앞의 단계들을 되돌리고, 실행은 `failed`로 끝납니다.

## 알림 받기

대시보드를 온종일 지켜보는 사람은 없습니다. `on_trouble`에 등록한 워크플로는 실행이 `held`가 되거나 실패할 때마다
시작됩니다. 이 워크플로는 실행, 상태, 사유가 담긴 `Trouble`을 받아 메시지를 보낼 수 있습니다.
[알림 예제](/ko/guides/database/)에서는 파일에 기록합니다.

```rust title="examples/alert-delivery/src/main.rs" items="report operators"
/// Somebody has to be notified in another way than by the webhook that does not
/// work. Here that is a file.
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

/// Started for every execution that fails or waits for an operator.
fn operators() -> Workflow<App, Trouble, String> {
    Flow::new("operators").step("report", report).build()
}
```

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// In production, a runner runs in every process of the service until the process ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook must not block the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

저장소의 모든 워크플로에 적용됩니다. 중간에 프로세스가 비정상 종료되어도 알림이 빠지거나 두 번 가지 않습니다. 지금
`on_trouble` 워크플로를 가진 러너가 없으면, 그런 러너가 생겼을 때 알립니다. 저장소가 `on_trouble` 워크플로를 처음 보기
전에 일어난 일은 알리지 않습니다. 알림 자체가 실패하면 아무에게도 알리지 않으니, 메시지가 제대로 도착하는지 확인할
다른 방법을 마련해 두세요.

## 실행 상태 확인하기

`client.explain(id)`는 `Explanation`을 반환합니다.

- `summary`: 실행의 상태, 현재 단계, 사유, 시작한 사람과 시각, 그리고 `revision`(기록할 때마다 커지는 번호로, 결정에
  함께 적습니다)
- `steps`: 각 단계의 진행 상황
- `offers`: 운영자가 할 수 있는 조치, 다른 사람의 승인이 필요한지, 단계의 멱등성 키. `leads_to`에는 조치한 뒤의 실행
  상태와 되돌릴 단계가 있습니다.
- `awaited`: 시그널, 타이머, 하위 실행을 기다리는 단계와 언제까지 기다리는지
- `proposal`: 누군가 제안해서 승인을 기다리는 조치

`client.history(id)`는 모든 이벤트를 시각, 일으킨 사람, 사유와 함께 반환합니다. 입력값과 출력값은 들어 있지 않습니다.
`client.list(&filter)`는 상태, 워크플로, 테넌트 등으로 실행을 찾습니다. 한도를 따로 정하지 않으면 한 페이지에
50개입니다.

이 결과는 모두 직렬화할 수 있고, 워크플로 코드가 없어도 됩니다. 동료가 쓸 관리 화면이나 도구에는 데이터베이스만 있으면
됩니다. [operate 예제](https://github.com/ranvier-rs/ranvier/tree/main/examples/operate)가 그런 도구이고, 같은 기능을
[HTTP로도](/ko/guides/operators/) 쓸 수 있습니다. 보류된 실행의 목록은 이렇게 만듭니다.

```rust title="examples/operate/src/desk.rs" items="list"
/// Everything that waits for an operator, one line for each.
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

실행은 ID 순서로 나옵니다. 끝난 실행이 아무리 많아도 끝나지 않은 실행은 빨리 찾습니다. 끝난 실행도 포함하는 필터로
찾으면, 페이지가 찰 때까지 끝난 실행도 모두 훑습니다.

| 상태 | 뜻 |
|---|---|
| `ready`, `running` | 스스로 진행합니다 |
| `waiting` | 다음 시도, 타이머, [시그널이나 하위 실행](/ko/guides/larger/)을 기다립니다 |
| `held` | 운영자의 결정을 기다립니다 |
| `paused` | 누군가 일시 정지했습니다. `client.resume(id)`로 재개합니다 |
| `completed`, `failed`, `cancelled`, `closed` | 끝났습니다 |

## 보류된 단계 결정하기

먼저 실제로 무슨 일이 있었는지 확인합니다. 은행이 응답하지 않았다면, 단계가 은행에 보낸 멱등성 키로 은행에 조회합니다.
그다음 결정을 기록합니다.

| 결정 | 뜻 | 그다음 |
|---|---|---|
| `Happened(value)` | 부수 효과가 일어났고, 결과는 `value`입니다 | 다음 단계가 `value`로 시작합니다 |
| `DidNotHappen` | 부수 효과가 일어나지 않았습니다 | 거절되었을 때처럼 앞의 단계들을 되돌립니다 |
| `RunAgain` | 단계를 다시 실행합니다 | 단계를 한 번 더 시도합니다 |

되돌리기가 보류되었다면, `DidNotHappen`은 되돌리기가 일어나지 않았다는 뜻입니다. 그 단계는 그대로 두고 나머지
되돌리기를 계속합니다.

[주문 예제](/ko/start/)의 테스트입니다. 은행이 응답하지 않았습니다. Kim이 확인해서 결정을 제안하고, Lee가 승인합니다.

```rust title="examples/order/src/tests.rs" items="two_people_decide_when_the_bank_does_not_answer"
#[tokio::test]
async fn two_people_decide_when_the_bank_does_not_answer() {
    let shop = open();
    let (status, _) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 503);
    assert_eq!(shop.books(), [2, 1, 0, 0]);

    // Kim asks the bank about the idempotency key of the payment. The bank has the
    // money, and Lee approves.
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

    // A client that sends the request again gets the result.
    let (status, body) = shop.order("o-1", "book", "silent", "kim@example.com").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(shop.books(), [2, 1, 1, 1]);
    shop.close().await;
}
```

- 결정에는 근거로 삼은 `revision`이 들어갑니다. 그 뒤에 기록된 것이 있으면 `ActError::Stale`로 거절됩니다. 실행을 다시
  확인하세요.
- 부수 효과를 되풀이하거나 남겨 둘 수 있는 결정은 **다른 사람**이 승인해야 적용됩니다. 그때까지는 아무것도 바뀌지
  않습니다. 승인 없이 적용되는 것은 단계나 되돌리기를 다시 실행하는 경우뿐이며, 그것도 재시도할 수 있는 단계이거나
  데이터베이스 트랜잭션이 롤백된 경우에 한합니다.
- 자동화 도구(`Caller::agent`)는 제안만 할 수 있고 승인은 할 수 없습니다.
- 모든 결정은 사유, 결정한 사람과 함께 저널에 기록됩니다.
- `Action::Reject`는 제안을 거절합니다. 제안한 사람이 제안을 거둘 때도 이것을 씁니다.

`Caller`는 애플리케이션이 인증한 사용자이고, Ranvier는 그 이름을 그대로 믿습니다. 같은 사람은 요청이 어디서 오든 이름이
같아야 합니다. 그렇지 않으면 자기가 제안한 것을 자기가 승인할 수 있습니다.

### 값 바로잡기

`Happened`로 전달한 값은 전달할 때 검사하지 않습니다. 값의 타입은 워크플로 코드만 알기 때문입니다. 다음 단계가 그 값을
읽지 못하면 실행은 다시 보류됩니다. 그러면 같은 단계에 대해 `Happened`로 한 번 더 결정하세요. 아직 아무것도 그 값을 쓰지
않았다면, 타입은 맞고 내용만 틀린 값도 이렇게 고칠 수 있습니다.

```rust title="examples/operate/src/tests.rs" items="a_value_of_the_wrong_type_is_given_again"
#[tokio::test(start_paused = true)]
async fn a_value_of_the_wrong_type_is_given_again() {
    let Desk {
        client, kim, lee, ..
    } = desk().await;
    let pay = |value: &str| {
        format!(r#"{{"settle": {{"step": "pay", "decision": {{"happened": {value}}}}}}}"#)
    };
    // The next step expects a string.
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

## 있는 그대로 닫기

끝까지 진행할 수 없는 실행도 있습니다. 옛 워크플로의 코드가 없어졌거나, 값을 암호화한 키가 삭제되었거나, 되돌리기가
앞으로도 성공할 수 없어서 누군가 직접 바로잡은 경우입니다. `Action::Close`는 이런 실행을 끝냅니다. 아무것도 되돌리지
않고, 다른 사람의 승인이 필요하며, 워크플로 코드와 키가 없어도 됩니다.

```rust title="examples/operate/src/tests.rs" items="an_execution_that_no_code_goes_on_with"
/// The workflow was removed from the service, but one execution was left behind.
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

대신 무엇을 했는지 사유에 적으세요. 나중에 남는 기록은 그것뿐입니다. 실행은 `held` 상태이고 그 안에서 더 진행 중인
것이 없을 때만 닫을 수 있습니다. 상위 실행의 단계가 닫힌 실행을 기다리고 있었다면, 그 단계가 일어났는지 아무도 알 수
없으므로 이번에는 상위 실행이 보류됩니다.

## 일시 정지와 취소

- `client.pause(id)`: 새 단계를 시작하지 않습니다. 이미 실행 중인 단계는 마저 끝나고, 그 결과가 저널에 기록됩니다.
  누군가 읽고 있는 [스트림](/ko/guides/streams/)은 일시 정지할 수 없습니다.
- `client.cancel(id)`: 완료된 단계들을 되돌립니다. 결과를 알 수 없는 단계가 있으면, 먼저 그 단계에 대한 결정을
  기다립니다.

## 실행 다시 시작하기

실패하거나 취소된 실행은 이미 단계들을 되돌린 상태입니다. 원인을 해결했으면 `restart`로 같은 입력의 새 실행을
시작합니다. [급여 예제](/ko/guides/people/)는 마감된 달이 다시 열리면 이렇게 합니다.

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
    // Requesting it twice makes one change.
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

새 실행은 첫 단계부터 시작하고 같은 테넌트에 속합니다. 새 실행의 저널에는 어느 실행을 다시 시작한 것인지가, 이전 실행의
저널에는 새 실행의 ID가 기록됩니다. 같은 두 ID로 `restart`를 다시 호출해도 안전합니다. 새로 시작되는 것은 없습니다.
그사이 워크플로에 새 버전이 나왔다면 [업그레이드](/ko/guides/changing/)가 입력을 새 버전에 맞게 바꿉니다.

이렇게 다시 시작할 수 없는 경우가 하나 있습니다. 결과를 기다리지 않고 단계를 이미 처리한 뒤에 그 결과가 늦게
도착했고, 부수 효과가 남아 있을 수 있다고 알리는 경우입니다. 이때는 `explain`이 다시 시작을 제안하지 않습니다. 상대 시스템을
확인하고, 새로 시작해도 된다고 판단되면 새 실행을 시작하세요.

`client.restart`는 애플리케이션 코드에서 씁니다. 워크플로를 인자로 받고 그 `allow`를 검사합니다. 운영자는 코드 없이
`Action::Restart { new_id }`로 같은 일을 하며, 운영 화면을 쓸 수 있는 사람은 모든 워크플로에 이것을 할 수 있습니다.
자동화 도구는 제안할 수 있습니다. 스트림이 있는 워크플로는 이렇게 다시 시작할 수 없습니다. 항목을 받을 사람이 없기
때문입니다.

## 결정할 일 줄이기

운영자가 결정해야 하는 일은 모두, 부수 효과가 일어났는지 프로그램이 확인할 수 없는 단계에 관한 것입니다. 다음과 같이
하면 줄어듭니다.

- 상대 서비스가 멱등성 키를 받는다면 단계를 `.repeatable()`로 만듭니다.
- 아무 일도 없었던 것이 확실할 때, 예를 들어 연결 자체가 되지 않았을 때는 `Failure::temporary`를 반환합니다. HTTP에서
  어떻게 하는지는 [알림 예제](/ko/guides/database/)에 있습니다.
- 부수 효과가 여러분의 데이터베이스 안에서 일어난다면 `step_tx`를 씁니다. `step_tx`는 그 변경을 저널과 함께 커밋하므로
  결과를 모르는 일이 생기지 않습니다.
