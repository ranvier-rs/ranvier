---
translates: 38908cfffed4bd5ddeea56ac162819e7e94ae52c
title: 로그, 트레이스, 메트릭
description: 실행의 트레이스와 메트릭을 OpenTelemetry collector로 보내거나 Prometheus가 수집하게 합니다
---

`ranvier-observe`는 실행의 트레이스와 메트릭을 밖으로 내보냅니다. 실행 하나가 트레이스 하나이며, 실행을 시작한 요청부터 마지막 단계까지
이어집니다. 그 단계가 며칠 뒤에 다른 프로세스에서 실행되더라도 마찬가지입니다.

```rust title="examples/operate/src/service.rs" items="telemetry"
/// The logs of the service, together with its traces and metrics.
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

`send_to`는 HTTP로 OTLP를 받는 collector의 주소입니다. 지정하지 않으면 프로세스 밖으로 아무것도 보내지 않으며, 메트릭은
[Prometheus가 수집해 갈 때](#prometheus)만 볼 수 있습니다. 이미 쓰고 있는 subscriber에 [layer](https://docs.rs/tracing-subscriber)를
추가하세요. layer는 그 subscriber의 필터를 통과한 것만 봅니다. 로그 레벨이 `INFO`이면 아래에 나오는 것이 모두 포함됩니다.

[`Service`](/ko/guides/running/)가 멈춘 뒤 `telemetry.shutdown()`을 호출해 아직 보내지 못한 데이터를 보내세요. collector가 응답하지
않아도 서비스는 평소대로 동작하고, 보내지 못한 내용은 로그에 남습니다.

## 스팬과 메트릭

| 스팬 | 설명 |
|---|---|
| `refund pay` | 워크플로 `refund`의 단계 `pay`나 그 되돌리기를 한 번 시도한 것. `execution`, `attempt`, `outcome` 속성이 붙습니다 |
| `refund completed` | 실행의 끝. 다른 종료 상태라면 `refund failed` 등이 됩니다 |
| `GET /orders/{id}` | HTTP 요청. [아래](#http-요청)를 참고하세요 |

단계 안에서 하는 일은 그 단계의 스팬 아래에 들어갑니다. 단계 안의 `tracing::info!`나, 자체 스팬을 만드는 클라이언트를 통한 호출이 그렇습니다.
일시적으로 실패했거나 결과를 알 수 없는 시도는 오류로 표시됩니다. 거절(refusal)은 예상된 결과이므로 오류가 아닙니다.

| 메트릭 | 레이블 | 설명 |
|---|---|---|
| `ranvier.step.duration` | `workflow`, `step`, `undo`, `outcome` | 시도마다 걸린 시간(초)과 시도 횟수 |
| `ranvier.execution.ended` | `workflow`, `state` | 러너가 끝낸 실행 |
| `ranvier.execution.held` | `workflow` | [운영자를 기다리는](/ko/guides/stopped/) 실행 |
| `ranvier.execution.late` | `workflow` | 이어 갈 수 있는 상태로 1분 넘게 있는데 어느 러너도 가져가지 않은 실행 |

마지막 두 메트릭은 `telemetry.watch(&client)`를 호출해야 생기며, 1분마다 저장소에서 셉니다. 이것을 호출한 프로세스는 모두 같은 값을
보고하므로 합계가 아니라 최댓값으로 집계하세요. 알림을 두 개만 만든다면 이 두 가지로 하세요. `held`가 팀이 대응하는 데 걸리는 시간보다 오래
0보다 클 때, 그리고 `late`가 0보다 클 때입니다.

직접 메트릭을 기록할 때도 `tracing`만 있으면 됩니다.

```rust title="examples/operate/src/service.rs" items="tell"
async fn tell(_: Cx<()>, payment: String) -> std::result::Result<String, Failure> {
    tracing::info!(monotonic_counter.letters = 1, language = "en");
    Ok(format!("we have sent it back: {payment}"))
}
```

필드 이름의 접두사가 메트릭 종류를 정합니다. 증가만 하는 값에는 `monotonic_counter.`를 쓰고, 그 밖에 `counter.`, `gauge.`, `histogram.`이
있습니다. 나머지 필드는 레이블이 됩니다. 값의 종류가 적은 필드만 쓰고, ID는 절대 쓰지 마세요.

## 트레이스 샘플링

`share_of_traces(0.1)`은 트레이스 열 개 가운데 하나를 남기며, 남긴 트레이스는 일부만 빠지는 일 없이 통째로 남습니다. 메트릭은 그래도 전부 셉니다.

## 민감한 값 가리기

필드 이름에 `password`, `secret`, `token`, `authorization`, `cookie`, `session`, `api_key`, `credit_card`, `ssn`, `email`,
`phone`이나 이와 비슷한 몇몇 단어가 들어 있으면, 이름을 어떻게 썼든 그 값을 가립니다. `hide`로 가릴 단어를 직접 추가할 수 있습니다. 이런 레이블이
붙은 메트릭은 아예 기록하지 않습니다.

필드 이름만 검사하고 메시지 문자열은 검사하지 않습니다. `tracing::error!("cannot charge {card}")`라고 쓰면 텔레메트리와 로그 양쪽에
카드 번호가 드러납니다. `tracing::error!(card, "cannot charge it")`처럼 쓰세요.

## HTTP 요청

`http` feature를 켜면 `Routes::policy(telemetry.requests())`가 요청마다 스팬을 만들고 걸린 시간을 잽니다. 모든 라우트를 감싸도록
적용하세요.

요청을 처리하는 중에 시작한 실행은 그 요청의 트레이스에 속합니다. 여러분의 다른 서비스만 이 서비스를 호출한다면
`telemetry.requests().from_other_services()`로 그 서비스들이 보낸 트레이스를 이어 가게 하세요. 외부에 공개된 엔드포인트에는 쓰지 마세요.
그 헤더를 보낼 수 있는 사람이 어떤 트레이스를 남길지 정하게 됩니다.

메트릭은 `http.server.request.duration`이며, 메서드, 라우트, 상태 코드가 레이블로 붙습니다.

## Prometheus

`telemetry.prometheus()`는 메트릭을 Prometheus가 읽는 텍스트 형식으로 반환합니다. 이것을 `Inspector::metrics`에 넘기면
[운영 API](/ko/guides/operators/)가 `/metrics`에서 제공합니다. 운영 API의 다른 엔드포인트처럼 자격 증명이 필요합니다.

```yaml
scrape_configs:
  - job_name: refunds
    authorization: { credentials_file: /run/secrets/prometheus }
    static_configs: [{ targets: ["refunds:9090"] }]
```

그 자격 증명에는 역할이 필요 없지만, `all_tenants`는 있어야 합니다.
