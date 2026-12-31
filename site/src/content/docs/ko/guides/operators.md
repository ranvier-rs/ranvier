---
translates: 6bb6b6bf6dfa503baff29010b72270b0d0305c4a
title: 운영 API
description: 운영자와 운영 도구가 실행을 조회하고 조치할 수 있는 별도의 HTTP API를 제공합니다
---

[멈춘 실행](/ko/guides/stopped/)에 대해 운영자가 보고 결정할 수 있는 것은 모두 HTTP로도 할 수 있습니다. `ranvier-inspector`는 이
API를 서비스와 같은 프로세스 안에서 별도의 포트로 제공합니다.

```rust title="examples/operate/src/service.rs" items="parts serve"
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

/// The operators have a port of their own, and can watch the service shut down. What they do
/// is recorded, and is still sealed after that.
pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config, audit: Log) -> Result {
    let telemetry = telemetry()?;
    telemetry.watch(client);
    let operators = std::fs::read_to_string(std::env::var("OPERATORS")?)?;
    let (runner, inspector) = parts(client, config, Credentials::read(&operators)?)?;
    let numbers = telemetry.clone();
    let inspector = inspector
        .audited(audit.clone())
        .metrics(move || numbers.prometheus());
    let operations = Server::bind(([127, 0, 0, 1], 9090), inspector)?;
    client.start(&refund(), "refund-1", &30).await?;

    let (serves, ends) = oneshot::channel::<()>();
    let seals = tokio::spawn(audit.run(async { _ = ends.await }));
    let service = Service::new().runner(runner).last(operations);
    let ended = service.run(terminated()).await;
    drop(serves);
    seals.await?;
    telemetry.shutdown().await?;
    Ok(ended?)
}
```

이 포트는 운영자 전용이므로 네트워크 밖에서 접근할 수 없게 하세요. 서버를 [`Service`](/ko/guides/running/)의 `last` 서버로 등록하면,
종료하는 동안 러너가 하던 일을 마무리하는 모습까지 운영자가 지켜볼 수 있습니다. 서버까지 가는 네트워크 경로를 믿을 수 없다면
`.tls(…)`로 서버에 인증서를 설정하세요. 요청을 엿볼 수 있는 사람은 그 안의 토큰도 얻게 됩니다.

## 인증과 권한

모든 요청에는 자격 증명이 필요하며, 자기 컴퓨터에서도 마찬가지입니다. 브라우저에 열린 웹 페이지는 어느 것이든 그 포트로 요청을 보낼 수
있습니다. 저널에 "일어나지 않았다"고 기록하는 API가 그런 요청을 받아들여서는 안 됩니다. 자격 증명은 목록이며, 애플리케이션이 시크릿을
보관하는 곳에서 읽어 옵니다.

```json
[
  { "token": "…", "subject": "kim", "tenant": "acme", "roles": ["operator"] },
  { "token": "…", "subject": "lee", "all_tenants": true, "roles": ["operator"] },
  { "token": "…", "subject": "nightly-report", "all_tenants": true, "agent": true }
]
```

- 토큰은 32자 이상입니다. `openssl rand -hex 32`로 만드세요. 서버는 토큰의 해시만 보관합니다.
- 사람마다 자기 토큰을 주세요. 저널에는 누가 결정했는지 기록되고, 어떤 결정은 두 사람이 동의해야 합니다. 여러 사람이 같은 토큰을 쓰면 이
  두 가지가 모두 의미를 잃습니다. 토큰을 교체하는 동안에는 한 사람이 토큰을 두 개 가질 수 있습니다.
- `tenant`가 있으면 그 테넌트의 실행만 볼 수 있습니다. 없으면 모든 테넌트에 접근하려는 것임을 `all_tenants`로 밝혀야 합니다.
- 목록에 있는 자격 증명은 모두 조회할 수 있습니다. `operator` 역할이 있으면 변경도 할 수 있습니다.
- `agent`는 자동화 도구입니다. `operator` 역할이 있으면 조치를 제안할 수 있고, 승인은 사람이 합니다.

목록은 서비스가 시작될 때 읽습니다. 목록에 잘못된 것이 있으면 서비스가 시작되지 않습니다.

## 실행 조회와 조치

터미널에서는 [`ranvier ops`](/ko/guides/terminal/)로, 브라우저에서는 [Studio](/ko/guides/studio/)로 이 모든 일을 할 수 있습니다. 여기에서는
직접 클라이언트를 만들 때를 위해 두 도구가 보내는 HTTP 요청을 설명합니다.

```sh
curl localhost:9090/v1/executions?state=held -H "authorization: Bearer $KIM"
curl localhost:9090/v1/executions/refund-1 -H "authorization: Bearer $KIM"
```

두 번째 응답에는 단계 목록, 운영자가 지금 할 수 있는 조치(`offers`)와 각 조치를 했을 때의 결과, 그리고 `revision`이 들어 있습니다.
조치를 보낼 때는 이 revision을 함께 보냅니다. 그래야 자기가 본 것과 다른 상태에 대해 조치하는 일이 없습니다.

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $KIM" \
    -H 'content-type: application/json' -d '{"revision": 3, "reason": "the bank has it",
    "action": {"kind": "happened", "step": "pay", "value": "p-7"}}'
```

```json
{ "outcome": "proposed", "revision": 4 }
```

이 결정이 틀리면 아무도 모르는 결제가 남을 수 있으므로, 다른 사람이 승인해야 합니다. Lee가 실행을 조회해 제안과 그 값을 확인한 뒤
revision 4를 승인합니다.

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $LEE" \
    -H 'content-type: application/json' -d '{"revision": 4, "action": {"kind": "approve"}}'
```

| `kind` | 필드 | 뜻 |
|---|---|---|
| `happened` | `step`, `value` | 단계나 그 되돌리기가 실제로 일어났습니다 |
| `did_not_happen`, `run_again` | `step` | 일어나지 않았습니다. 또는 다시 시도합니다 |
| `close` | 없음 | 실행을 지금 상태 그대로 끝냅니다 |
| `restart` | `new_id` | 같은 입력으로 새 실행을 시작합니다 |
| `approve`, `reject` | 없음 | 대기 중인 제안을 승인하거나 거절합니다 |

오류 응답은 모두 `Problem`입니다. `type`이 `/problems/stale`인 409는 조회한 뒤에 실행이 바뀌었다는 뜻이니 다시 조회하세요. `type`이
`/problems/busy`인 503은 같은 요청이 나중에는 성공할 수 있다는 뜻입니다.

응답에 저널의 값이 들어가는 경우는 대기 중인 제안의 값 하나뿐이며, 그것도 운영자만 볼 수 있습니다. 단계가 반환한 실패 사유는 목록에 있는
모든 자격 증명에 보입니다. 그들이 알면 안 되는 내용은 `Failure`에 적지 마세요.

## 다른 엔드포인트

| 엔드포인트 | 설명 |
|---|---|
| `GET /` | API 버전과, 서버가 여러분을 누구로 인식하는지 |
| `GET /v1/executions` | 실행 목록. `workflow`, `state`, `tenant`, `parent`, `unfinished`, `unchanged_for`(초)로 거를 수 있음 |
| `GET /v1/executions/{id}`, `…/history`, `…/definition` | 실행이 어디까지 갔는지, 지금까지 일어난 일, 그 단계들 |
| `POST /v1/executions/{id}/cancel`, `…/pause`, `…/resume` | 실행을 맡은 러너에게 취소, 일시 정지, 재개를 요청 |
| `GET /v1/store`, `PUT /v1/store/mode` | 저장소가 새 일을 받는지 여부. [모든 프로세스에 적용](/ko/guides/changing/#새-실행-받지-않기) |
| `GET /v1/schedules`, `POST …/{name}/hold`, `…/release`, `DELETE …/{name}` | [스케줄](/ko/guides/schedules/) |
| `GET /v1/runners`, `/v1/plans` | 살아 있는 러너와 그 정의 |
| `GET /v1/check` | 이 프로세스가 이어 갈 수 없는 실행. 모든 테넌트의 운영자만 |
| `GET /v1/audit`, `/v1/audit/check` | [운영자가 한 일](/ko/guides/audit/)과, 그 기록이 바뀌지 않았는지. 운영자만 |
| `GET /metrics` | 애플리케이션이 제공하는 경우 [메트릭](/ko/guides/watching/#prometheus). 모든 테넌트에 접근하는 자격 증명만 |
| `GET /healthz` | 이 서버가 응답하는지. 자격 증명 필요 없음 |

[OpenAPI 문서](https://github.com/ranvier-rs/ranvier/blob/main/crates/ranvier-inspector/openapi/v1.json)에 전부 나와 있으므로 이것으로
클라이언트를 만들 수 있습니다. `/v1` 안에서는 필드나 엔드포인트가 추가될 수는 있어도 뜻이 바뀌지는 않습니다. 클라이언트가 모르는 필드는 무시하게
만드세요.

이 API로 바꾼 내용은 [변조를 알아낼 수 있는 감사 로그](/ko/guides/audit/)에 기록할 수 있으며, 권한 없이 시도한 요청도 함께 남습니다.

## 사람을 대신하기

[Studio](/ko/guides/studio/)처럼 운영자가 로그인하는 애플리케이션은 자격 증명을 하나만 가지고, 요청마다 누구를 대신하는지 밝힙니다.

```json
{ "token": "…", "subject": "desk", "all_tenants": true,
  "acts_for": { "tenants": ["acme"], "roles": ["operator"] } }
```

```sh
curl localhost:9090/v1/executions -H "authorization: Bearer $DESK" \
    -H 'ranvier-for: kim' -H 'ranvier-for-tenant: acme' -H 'ranvier-for-roles: operator'
```

이때 결정한 사람은 `ranvier-for`에 적힌 사람이 되고, 저널에는 그 옆에 애플리케이션의 자격 증명이 `via`로 기록됩니다. 헤더에 적는 이름은
퍼센트 인코딩합니다. `*`는 모든 테넌트이며, `acts_for`에 `all_tenants`가 있을 때만 쓸 수 있습니다. 테넌트가 빠진 요청은 오류입니다.

[언제나 그렇듯](/ko/guides/people/#승인) 이런 자격 증명을 거쳐 온 사람은 제안할 수 있지만 승인할 수는 없습니다. `"approvals": true`로 승인도
허용할 수 있습니다. 그러면 서로 다른 두 사람이 동의했다는 것을 보장하는 것은 그 애플리케이션의 로그인뿐입니다. `startup::check`가 이를
보고하며, 누군가가 [승인](/ko/guides/production/)해야 합니다.
