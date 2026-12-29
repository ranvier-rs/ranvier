---
translates: 45301504a8c04164a91c83d55a2e02d4d78b5c6e
title: 어떻게 돌아가는지 보기
description: 실행의 trace와 metric을 OpenTelemetry collector나 Prometheus로 보냅니다
sidebar:
  order: 14
---

`ranvier-observe`는 실행이 어떻게 가는지 밖에 알립니다. 실행 하나가 trace 하나입니다. 시작한 요청부터 마지막 단계까지이고, 그 단계가 며칠
뒤에 다른 프로세스에서 돌아도 그렇습니다.

```rust title="examples/operate/src/service.rs" items="telemetry"
/// The log of the service, and next to it the traces and numbers.
fn telemetry() -> Result<Telemetry> {
    let mut observe = Observe::new("refunds").hide(["account"]);
    if let Ok(collector) = std::env::var("COLLECTOR") {
        observe = observe.send_to(collector);
    }
    let telemetry = observe.start()?;
    let log = tracing_subscriber::fmt::layer().with_filter(LevelFilter::INFO);
    let all = tracing_subscriber::registry().with(log);
    all.with(telemetry.layer().with_filter(LevelFilter::INFO))
        .try_init()?;
    Ok(telemetry)
}
```

`send_to`는 HTTP로 OTLP를 받는 collector의 주소입니다. 없으면 아무것도 프로세스를 떠나지 않고, metric은 [묻는 쪽](#prometheus)에
줍니다. 이미 쓰고 있는 subscriber에 [layer](https://docs.rs/tracing-subscriber)를 넣으면 subscriber가 통과시키는 것을 봅니다. 단계
`INFO`면 아래의 것이 모두 보입니다.

[`Service`](/ko/guides/running/)가 끝난 뒤에 `telemetry.shutdown()`을 부르세요. 남은 것을 보냅니다. collector가 답하지 않아도 서비스는
아무 일 없는 것처럼 돌고, 보내지 못한 것은 log에 나옵니다.

## 보이는 것

| span | |
|---|---|
| `refund pay` | 워크플로 `refund`의 단계 `pay`나 그 되돌리기를 한 번 시도한 것. `execution`, `attempt`, `outcome`이 있다 |
| `refund completed` | 실행의 끝. `refund failed` 등도 있다 |
| `GET /orders/{id}` | 요청. [아래](#요청)를 보라 |

단계가 하는 일은 그 span 안에 있습니다. 그 안의 `tracing::info!`나, 스스로 span을 만드는 클라이언트의 호출이 그렇습니다. 지금은 안 되었거나
어떻게 되었는지 말하지 않은 시도는 오류로 표시됩니다. 거절은 답이므로 오류가 아닙니다.

| metric | 함께 | |
|---|---|---|
| `ranvier.step.duration` | `workflow`, `step`, `undo`, `outcome` | 시도마다 걸린 초와 시도의 수 |
| `ranvier.execution.ended` | `workflow`, `state` | runner가 끝까지 데려간 실행 |
| `ranvier.execution.held` | `workflow` | [사람을 기다리는](/ko/guides/stopped/) 것 |
| `ranvier.execution.late` | `workflow` | 1분 넘게 이어 갈 수 있는데 아무 runner도 하지 않는 것 |

뒤의 둘은 `telemetry.watch(&client)`를 부르면 생기고, 1분마다 저장소에서 셉니다. 이것을 하는 프로세스는 모두 같은 수를 가지므로 합이
아니라 가장 큰 것을 보세요. 알림을 둘만 만든다면 이 둘입니다. `held`가 사람들에게 필요한 시간보다 오래 0보다 클 때, 그리고 `late`가
0보다 클 때입니다.

자기 수를 세는 데는 `tracing`만 있으면 됩니다.

```rust title="examples/operate/src/service.rs" items="tell"
async fn tell(_: Cx<()>, payment: String) -> std::result::Result<String, Failure> {
    tracing::info!(monotonic_counter.letters = 1, language = "en");
    Ok(format!("we have sent it back: {payment}"))
}
```

앞부분은 늘기만 하는 것에 `monotonic_counter.`, 그 밖에 `counter.`, `gauge.`, `histogram.`입니다. 나머지 필드는 label이 됩니다. 값의
가짓수가 적은 것만 쓰고, id는 절대 쓰지 마세요.

## trace의 일부만

`share_of_traces(0.1)`은 열 가운데 하나를 통째로 남깁니다. metric은 전부 셉니다.

## 프로세스를 떠나지 않는 것

이름에 `password`, `secret`, `token`, `authorization`, `cookie`, `session`, `api_key`, `credit_card`, `ssn`, `email`, `phone`과 몇 가지가
더 들어 있는 것은, 이름을 어떻게 썼든 값을 가립니다. `hide`로 자기 낱말을 더합니다. 그런 label이 있는 수는 아예 세지 않습니다.

이름을 보고, 글은 보지 않습니다. `tracing::error!("cannot charge {card}")`는 여기에서도 log에서도 모두에게 카드 번호를 알려 줍니다.
`tracing::error!(card, "cannot charge it")`라고 쓰세요.

## 요청

feature `http`가 있으면 `Routes::policy(telemetry.requests())`가 요청마다 span을 만들고 시간을 잽니다. 모든 경로를 감싸게 하세요.

요청 안에서 시작한 실행은 그 요청의 trace에 속합니다. 여러분의 다른 서비스만 이 서비스를 부른다면
`telemetry.requests().from_other_services()`로 함께 온 trace를 이어 가게 하세요. 아무나 부를 수 있는 곳에는 하지 마세요. 그 header를 보낼
수 있는 사람이 어느 trace를 남길지 정하게 됩니다.

metric은 `http.server.request.duration`이고 method와 경로와 status가 있습니다.

## Prometheus

`telemetry.prometheus()`는 Prometheus가 읽을 수 있는 글입니다. `Inspector::metrics`에 주면 [운영 API](/ko/guides/operators/)의
`/metrics`에 있습니다. 거기의 다른 것처럼 자격 증명이 필요합니다.

```yaml
scrape_configs:
  - job_name: refunds
    authorization: { credentials_file: /run/secrets/prometheus }
    static_configs: [{ targets: ["refunds:9090"] }]
```

그 자격 증명에는 역할이 필요 없고, `all_tenants`가 있어야 합니다.
