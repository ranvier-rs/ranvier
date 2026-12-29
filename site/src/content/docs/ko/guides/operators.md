---
translates: 2c165797693e10bdbe2c84a525e7de8039aae4b3
title: HTTP로 정하기
description: 운영하는 사람과 도구에게 실행을 다루는 API를 따로 줍니다
sidebar:
  order: 13
---

[멈춘 실행](/ko/guides/stopped/)에 대해 사람이 보고 정하는 것은 HTTP로도 있습니다. `ranvier-inspector`는 이것을 여러분의 서비스와 같은
프로세스에서, 다른 port에 둡니다.

```rust title="examples/operate/src/service.rs" items="parts serve"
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

/// The operators have a port of their own, and see how the service ends. What they do is
/// written down, and sealed also after that.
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

운영하는 사람의 것이므로 밖에서 이 port에 닿지 않게 하세요. [`Service`](/ko/guides/running/)의 `last` 서버이므로, runner가 하던 일을
마치는 것까지 볼 수 있습니다. 거기까지 가는 길이 안전하지 않으면 `.tls(…)`로 서버에 인증서를 주세요. 요청을 엿듣는 사람은 함께 가는
token을 갖게 됩니다.

## 누가 쓸 수 있는지

자격 증명 없이는 아무것도 되지 않습니다. 자기 컴퓨터에서도 그렇습니다. 브라우저의 아무 화면이나 그 port에 닿을 수 있고, "일어나지
않았다"를 저널에 적는 API가 그것을 화면에게서 받으면 안 됩니다. 자격 증명은 목록이고, 애플리케이션이 비밀을 두는 곳에서 읽습니다.

```json
[
  { "token": "…", "subject": "kim", "tenant": "acme", "roles": ["operator"] },
  { "token": "…", "subject": "lee", "all_tenants": true, "roles": ["operator"] },
  { "token": "…", "subject": "nightly-report", "all_tenants": true, "agent": true }
]
```

- token은 32자 이상입니다. `openssl rand -hex 32`로 만드세요. 서버는 hash만 가지고 있습니다.
- 사람마다 자기 것이 있어야 합니다. 저널은 누가 정했는지 말하고, 어떤 일에는 두 사람이 동의해야 합니다. 여럿이 함께 쓰는 token은 둘 다
  쓸모없게 만듭니다. token을 바꾸는 동안은 한 사람이 둘을 가질 수 있습니다.
- `tenant`가 있으면 그 tenant의 실행만 봅니다. 없으면 `all_tenants`로 일부러 그런 것이라고 말해야 합니다.
- 목록에 있는 사람은 모두 볼 수 있습니다. 역할 `operator`가 있으면 바꿀 수도 있습니다.
- `agent`는 자동화된 도구입니다. 역할 `operator`가 있으면 제안할 수 있고, 승인은 사람이 합니다.

목록은 서비스가 뜰 때 읽습니다. 잘못된 것이 있으면 서비스가 뜨지 않습니다.

## 보고 정하기

터미널에서는 [`ranvier ops`](/ko/guides/terminal/)로, 브라우저에서는 [Studio](/ko/guides/studio/)로 이 모든 것을 합니다. 자기
클라이언트를 만들 때를 위해 그 둘이 무엇을 하는지 설명합니다.

```sh
curl localhost:9090/v1/executions?state=held -H "authorization: Bearer $KIM"
curl localhost:9090/v1/executions/refund-1 -H "authorization: Bearer $KIM"
```

둘째 답에는 단계들, 지금 사람이 할 수 있는 일(`offers`)과 그다음에 일어날 일, 그리고 `revision`이 있습니다. 결정에는 그 `revision`을
넣습니다. 그래야 자기가 본 것과 다른 것에 대해 정하는 일이 없습니다.

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $KIM" \
    -H 'content-type: application/json' -d '{"revision": 3, "reason": "the bank has it",
    "action": {"kind": "happened", "step": "pay", "value": "p-7"}}'
```

```json
{ "outcome": "proposed", "revision": 4 }
```

아무도 모르는 결제를 남길 수 있는 결정이므로 다른 사람이 동의해야 합니다. Lee가 실행을 보고, 제안과 그 값을 보고, revision 4를
승인합니다.

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $LEE" \
    -H 'content-type: application/json' -d '{"revision": 4, "action": {"kind": "approve"}}'
```

| `kind` | 함께 주는 것 | |
|---|---|---|
| `happened` | `step`, `value` | 단계나 그 되돌리기가 일어났다 |
| `did_not_happen`, `run_again` | `step` | 일어나지 않았다, 또는 다시 해 보라 |
| `close` | | 실행을 있는 그대로 끝낸다 |
| `restart` | `new_id` | 같은 입력으로 다른 실행을 시작한다 |
| `approve`, `reject` | | 제안된 것에 대해 |

성공이 아닌 답은 `Problem`입니다. `type`이 `/problems/stale`인 409는 실행이 그사이 바뀌었다는 뜻이니 다시 보세요. `type`이
`/problems/busy`인 503은 같은 요청이 나중에는 될 수 있다는 뜻입니다.

저널의 값이 있는 답은 제안의 값 하나뿐이고, 그것도 `operator`만 봅니다. 단계가 말한 까닭은 목록에 있는 모두에게 보입니다. 그들이 알면 안
되는 것을 `Failure`에 적지 마세요.

## 나머지

| | |
|---|---|
| `GET /` | API의 버전들과, 서버가 여러분을 누구로 아는지 |
| `GET /v1/executions` | `workflow`, `state`, `tenant`, `parent`, `unfinished`, `unchanged_for`(초) |
| `GET /v1/executions/{id}`, `…/history`, `…/definition` | 어디까지 갔는지, 무슨 일이 있었는지, 단계들 |
| `POST /v1/executions/{id}/cancel`, `…/pause`, `…/resume` | |
| `GET /v1/store`, `PUT /v1/store/mode` | 저장소가 무엇을 받는지. [모든 프로세스에 적용된다](/ko/guides/changing/#새-일을-받지-않기) |
| `GET /v1/schedules`, `POST …/{name}/hold`, `…/release`, `DELETE …/{name}` | [일정](/ko/guides/schedules/) |
| `GET /v1/runners`, `/v1/plans` | 살아 있는 runner와 그 정의 |
| `GET /v1/check` | 이 프로세스가 이어 갈 수 없는 실행 |
| `GET /v1/audit`, `/v1/audit/check` | [사람이 한 일](/ko/guides/audit/)과, 그것이 적힌 그대로인지. `operator`만 |
| `GET /metrics` | 애플리케이션이 주면 [metric](/ko/guides/watching/#prometheus). 모든 tenant를 보는 사람만 |
| `GET /healthz` | 이 서버가 답하는지. 누구나 |

[OpenAPI 문서](https://github.com/ranvier-rs/ranvier/blob/next/crates/ranvier-inspector/openapi/v1.json)에 전부 있고, 그것으로
클라이언트를 만들 수 있습니다. `/v1` 안에서는 더해지는 것은 있어도 뜻이 바뀌는 것은 없습니다. 모르는 것은 무시하게 만드세요.

사람이 여기서 바꾸는 것은 [아무도 고칠 수 없는 log](/ko/guides/audit/)에 적을 수 있습니다. 해 보았지만 권한이 없던 사람도 함께 적힙니다.

## 사람을 대신하기

[Studio](/ko/guides/studio/)처럼 운영하는 사람이 로그인하는 애플리케이션은 자격 증명을 하나 가지고, 요청마다 누구를 대신하는지 말합니다.

```json
{ "token": "…", "subject": "desk", "all_tenants": true,
  "acts_for": { "tenants": ["acme"], "roles": ["operator"] } }
```

```sh
curl localhost:9090/v1/executions -H "authorization: Bearer $DESK" \
    -H 'ranvier-for: kim' -H 'ranvier-for-tenant: acme' -H 'ranvier-for-roles: operator'
```

그러면 정한 사람은 그 사람이고, 저널에는 그 옆에 `via`로 자격 증명이 있습니다. 이름은 percent-encoding으로 적습니다. `*`는 모든 tenant이고,
`acts_for`에 `all_tenants`가 있어야 합니다. 애플리케이션이 tenant를 잊으면 오류입니다.

[언제나처럼](/ko/guides/people/#승인) 이렇게 온 사람은 제안할 수 있고 승인할 수 없습니다. `"approvals": true`가 승인을 켜고, 그때부터 두
사람이 동의했다는 것을 지키는 것은 그 애플리케이션의 로그인뿐입니다. `startup::check`가 그렇게 말하고, 누군가가
[받아들여야](/ko/guides/production/) 합니다.
