---
translates: 4fe1d712b4deef4e1a91215c277e8ccf7de23f03
title: 운영에 넣기 전에
description: 시험 삼아 해 볼 때만 좋은 설정으로는 뜨지 않게 합니다
sidebar:
  order: 19
---

시험 삼아 해 볼 때는 좋고 다른 모두에게는 나쁜 설정이 있습니다. 잊어버리는 저장소, 시험용 계정, 예제에서 가져온 열쇠입니다.
`startup::check`는 애플리케이션의 부분마다 그런 것이 있는지 묻고 한꺼번에 말합니다. 그다음에 어떻게 할지는 여러분이 정합니다. 운영에서는
뜨지 마세요.

```rust title="examples/operate/src/service.rs" items="parts"
/// What runs, if the service may start with this configuration.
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

아무도 대신 불러 주지 않고, 파일이나 환경 변수를 읽지도 않습니다. `profile`이 어디에서 오는지는 여러분이 정합니다.

| `Profile` | |
|---|---|
| `Development` | 실패하지 않는다. 무엇이 걸릴지는 보고에 있다 |
| `Production` | 아무도 받아들이지 않은 것이 걸리면 실패한다 |

## 찾는 것

| id | 말하는 것 | |
|---|---|---|
| `memory-store` | `Client`, `Runner` | 저널이 프로세스와 함께 사라진다. 아무도 받아들일 수 없다 |
| `short-grace` | `Runner` | 효과가 있는 단계가 걸릴 수 있는 시간보다 프로세스가 먼저 끝난다. 그 단계는 사람을 기다리게 된다 |
| `silent-trouble` | `Runner` | [문제](/ko/guides/stopped/#알림-받기)를 알릴 워크플로가 없어서 아무도 모른다 |
| `delegated-approval` | `Inspector` | 자격 증명 하나가 [다른 사람의 이름으로 승인할 수 있다](/ko/guides/operators/#사람을-대신하기) |

애플리케이션은 자기에 대해 더 많이 압니다. `Reviewed`를 구현한 것이면 무엇에든 물을 수 있습니다.

```rust title="examples/operate/src/service.rs" items="Config"
#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// What somebody answers for, although it does not belong into production.
    #[serde(default)]
    pub(crate) accepted: Vec<Accepted>,
}
```

`Finding::fatal`은 받아들일 수 없습니다. 무엇이 잘못되었는지는 말하고, 값은 말하지 마세요. 보고는 log에 남습니다.

## 받아들이기

까닭이 있을 때도 있습니다. 그러면 누군가가 어느 날까지 책임집니다.

```json
{
  "id": "silent-trouble",
  "owner": "kim",
  "reason": "somebody looks at the list every morning until the messages work",
  "until": "2027-03-31"
}
```

UTC로 그날이 지나면 애플리케이션은 더 뜨지 않습니다. 실패할 때만이 아니라 이따금 보고를 보세요. 받아들인 것도 거기에 있습니다. 이미 돌고
있는 애플리케이션이 날이 지났다고 멈추지는 않습니다.
