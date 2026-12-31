---
translates: 29c7c56acd4b95cd57fe2740c259db536e0ee997
title: 프로덕션 준비하기
description: 개발용으로만 쓸 설정으로는 프로덕션에서 서비스가 시작되지 않게 합니다
---

시험해 볼 때는 괜찮지만 프로덕션에서는 위험한 설정이 있습니다. 인메모리 저장소, 테스트 계정, 예제에서 그대로 가져온 키 같은 것입니다.
`startup::check`는 애플리케이션의 각 부분에 이런 설정이 있는지 확인하고 찾은 것을 한꺼번에 보고합니다. 그다음에 어떻게 할지는
여러분이 정합니다. 프로덕션에서는 서비스를 시작하지 마세요.

```rust title="examples/operate/src/service.rs" items="parts"
/// What runs, if this configuration allows the service to start.
pub(crate) fn parts<S: Store>(
    client: &Client<S>,
    config: &Config,
    operators: Credentials,
) -> std::result::Result<(Runner<S, ()>, Inspector<S>), Report> {
    let runner = Runner::new(client, (), Flows::new().with(refund()));
    let inspector = Inspector::new(client, operators).runner(runner.handle());
    let parts: [&dyn Reviewed; 3] = [&runner, &inspector, config];
    startup::check(config.profile, &parts, &config.accepted)?;
    Ok((runner, inspector))
}
```

Ranvier가 `startup::check`를 대신 호출해 주지는 않으며, 파일이나 환경 변수도 읽지 않습니다. `profile`을 어디에서 가져올지는 여러분이
정합니다.

| `Profile` | 동작 |
|---|---|
| `Development` | 실패하지 않습니다. 프로덕션이었다면 시작을 막았을 항목은 보고에 나옵니다 |
| `Production` | 승인되지 않은 항목이 하나라도 있으면 실패합니다 |

## 기본 검사 항목

| ID | 보고하는 곳 | 뜻 |
|---|---|---|
| `memory-store` | `Client`, `Runner` | 저장소가 메모리에 있어서 프로세스가 끝나면 저널도 사라집니다. 승인할 수 없습니다 |
| `short-grace` | `Runner` | 반복하면 안 되는 단계가 종료 유예 시간보다 오래 걸릴 수 있습니다. 그 단계가 실행되는 중에 프로세스가 끝나면 단계는 운영자를 기다립니다 |
| `silent-trouble` | `Runner` | 실패하거나 보류된 실행을 [알리는](/ko/guides/stopped/#알림-받기) 워크플로가 없어서 아무도 알아차리지 못합니다 |
| `delegated-approval` | `Inspector` | 자격 증명 하나가 [다른 사람을 대신해 승인할 수 있습니다](/ko/guides/operators/#사람을-대신하기) |

애플리케이션 고유의 설정은 애플리케이션이 가장 잘 압니다. 여러분의 타입에 `Reviewed` 트레이트를 구현하고 함께 검사에 넘기세요.

```rust title="examples/operate/src/service.rs" items="Config"
#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// Settings that do not belong in production, but that somebody takes responsibility for.
    #[serde(default)]
    pub(crate) accepted: Vec<Accepted>,
}
```

`Finding::fatal`은 승인할 수 없습니다. 검사 항목의 설명에는 무엇이 잘못되었는지만 적고 값 자체는 적지 마세요. 보고는 로그에 남습니다.

## 검사 항목 승인하기

그래도 시작해야 할 이유가 있을 때가 있습니다. 그러면 누군가가 정해진 날짜까지 그 항목을 책임지고 승인합니다.

```json
{
  "id": "silent-trouble",
  "owner": "kim",
  "reason": "somebody looks at the list every morning until the messages work",
  "until": "2027-03-31"
}
```

그 날짜가 지나면(UTC 기준) 애플리케이션은 다시 시작되지 않습니다. 검사가 실패할 때만이 아니라 주기적으로 보고를 확인하세요. 승인된 항목도
보고에 모두 나옵니다. 이미 실행 중인 서비스는 날짜가 지나도 멈추지 않습니다.
