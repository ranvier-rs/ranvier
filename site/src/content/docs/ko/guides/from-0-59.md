---
translates: 35e02fc0f1a86d1b02cde5f99bba7e027a4d1dfc
title: 0.59에서 오기
description: 이름이 바뀐 것, 뜻이 달라진 것, 그리고 끝나지 않은 실행을 어떻게 할지
sidebar:
  order: 21
---

0.60은 새로 썼습니다. 0.59와 같은 일을 다른 코드로 합니다. 0.59의 타입과 macro는 하나도 없고, 0.59의 저널을 읽지 않습니다. 그러니
dependency를 올리는 일이 아닙니다. 워크플로를 다시 쓰고(더 짧아집니다), 옛것이 먼저 끝나게 두어야 합니다.

Rust 1.94가 필요하고, 저널을 남기려면 PostgreSQL 15가 필요합니다. Redis 저장소는 없어졌습니다.

## 어느 crate인지

| 0.59 | 0.60 |
|---|---|
| `ranvier-core`, `ranvier-runtime`, `ranvier-macros` | `ranvier`. macro는 없다 |
| feature `persistence-postgres`를 켠 `ranvier` | `postgres`를 켠 `ranvier` |
| `ranvier-http` | `ranvier-http`, 또는 `ranvier`의 feature `http`를 켜고 `ranvier::http` |
| `ranvier-openapi`, `ranvier-inspector`, `ranvier-observe`, `ranvier-audit` | 같은 이름 |
| `ranvier-cli` | 같은 이름. 0.60의 CLI와 0.59의 Inspector는 서로 말이 통하지 않고, 거꾸로도 그렇다 |

`ranvier`는 `sqlx` 0.9를 씁니다. 애플리케이션이 0.8을 쓴다면, 돌면서 이어 붙이는 query는 `sqlx::AssertSqlSafe`로 감싸야 합니다.

## 이름이 바뀐 것

| 0.59 | 0.60 |
|---|---|
| `Transition`, `#[transition]` | 단계. `Cx<App>`와 앞 단계의 값을 받아 `Result<Out, Failure>`를 주는 async 함수 |
| `Axon::new("order").then(…)` | `Flow::new("order").step("charge", charge)….build()`. `Workflow`가 된다 |
| `Resources` | 여러분의 애플리케이션. 모든 단계가 `Cx`로 닿는다 |
| `Bus` | 없다. 단계에 필요한 것은 받는 값이나 애플리케이션에 있다 |
| `Outcome::Next(value)` | `Ok(value)` |
| `Outcome::Fault(error)` | `Err(Failure::refused(…))`나 [다른 것](/ko/start/#단계) |
| `Outcome::effect_unknown()` | `Err(Failure::unknown(…))` |
| `Outcome::Branch`, `branch` | [`choose`](/ko/guides/larger/#길-고르기) |
| `Outcome::Jump` | 목록은 `each`가 돈다. 그 밖에는 단계가 다음 실행을 시작한다 |
| `Outcome::Emit` | 단계가 자기 트랜잭션에서 쓰는 행, 또는 [다른 워크플로](/ko/guides/larger/#다른-워크플로) |
| `parallel` | `all`. 갈래마다 자기 타입을 가진 워크플로다 |
| `then_compensated(step, undo)`, `SagaPolicy` | `.step("charge", charge).undo(refund)`. 되돌리기는 늘 켜져 있다 |
| `then_with_retry`, `then_with_timeout` | `.retry(…)`, `.timeout(…)` |
| `with_dlq_policy`, sink | [멈춘](/ko/guides/stopped/) 실행과, [문제를 알리는](/ko/guides/stopped/#알림-받기) 워크플로 |
| `execute(input, &resources, &mut bus)` | runner가 있는 아무 프로세스에서나 돌게 하려면 `client.start(…)`, 끝을 기다리려면 `local.run(…)` |
| `PersistenceStore` | `PgStore`나 `MemoryStore`. 모든 실행에 저널이 있다 |
| `StreamingAxon` | [스트림](/ko/guides/streams/). 앞과 뒤에 단계를 둘 수 있다 |
| `Schematic` | 정의. `plans`와 `ranvier schematic diff`로 본다 |

HTTP에서는 이렇습니다.

| 0.59 | 0.60 |
|---|---|
| `Ranvier::http().bind(…).get(path, axon)` | `Routes::new().get(path, handler)`와 `Server::bind(address, routes)` |
| 경로마다 뒤에 있던 워크플로 | async 함수. 시작할 워크플로가 있으면 거기에서 시작한다 |
| `RouteSpec` | `Route`. 무엇을 읽고 답하는지는 handler의 signature에 있다 |
| `get_json_out`, `post_validated_json_out` 등 | `get`, `post` 등. `Json<T>`나 `Valid<Json<T>>`를 인자와 답으로 쓴다 |
| `AuthGuard`, `IamPolicy` | 사용자를 아는 [여러분의 인자](/ko/guides/signing-in/) |
| `IdempotencyGuard` | [`Idempotency`](/ko/guides/twice/), 또는 그냥 실행의 id |
| `ErrorBody` | `Problem`. 클라이언트들이 옛 형식을 안다면 [layer](/ko/guides/http/#handler는-함수다)로 그렇게 쓸 수 있다 |
| `layer`, `fallback_service` | `layer`, `service` |

## 뜻이 달라진 것

- **오류는 효과가 어떻게 되었는지 말합니다.** 0.59에서는 모든 fault가 앞의 단계를 되돌렸습니다. 이제 거절만 그렇게 합니다. `Fault`를 주던
  곳을 하나하나 보면서, 그래도 일어났을 수 있는지 물으세요. 답이 없는 요청은 `Failure::unknown`이고 사람이 정합니다.
- **도중에 끊긴 단계를 저절로 다시 하지 않습니다.** 두 번 해도 되면 `.repeatable()`이라고 말하세요. 데이터베이스에만 쓰는 단계라면
  [`step_tx`](/ko/guides/database/#데이터베이스에서-하는-단계)로 만드세요. 정확히 한 번 합니다.
- **되돌리는 함수는 단계가 받은 것과 준 것을 받습니다.** 무엇을 되돌려야 하는지 찾지 않아도 됩니다. 하나가 되지
  않아도 나머지는 되돌리고, 그다음에 실행이 사람을 기다립니다. 다 치우지 못한 것의 목록을 따로 볼 필요 없이 `explain`이
  말해 줍니다.
- **다음 단계가 받는 것은 단계가 준 값뿐입니다.** 뒤의 단계를 위해 `Bus`에 넣던 것은 값에 있어야 합니다.
- **오류는 글입니다.** 프로그램이 가려야 하는 것은 값입니다. enum을 주고 `choose` 하세요.
- **한 id로 두 번 시작하면 실행은 하나입니다.** 주문 번호처럼 그 일의 것인 id를 쓰세요.
- **Inspector에는 자격 증명 없는 모드가 없습니다.** 자기 컴퓨터에서도 그렇습니다.

## 어떤 순서로

1. 워크플로를 다시 쓰고, 쓰기마다 프로세스를 죽이는 [시험](/ko/guides/testing/)을 합니다. [시작하기](/ko/start/)에 결제가 있는 주문이
   있습니다. 0.59의 `saga-compensation`이 하던 일입니다.
2. 경로를 다시 씁니다. 클라이언트가 달라진 것을 알게 될지는 두 버전의 OpenAPI 문서를 비교하면 나옵니다.
3. 옛 실행을 끝냅니다. 더 시작하지 말고, 아무것도 남지 않을 때까지 0.59의 `ranvier ops open`으로 봅니다. 사람이 필요한 것은 지금
   처리해야 합니다. 0.60은 그것을 모릅니다.
4. 0.60을 배포합니다. 저널의 표 이름에는 0.59의 표에 없는 앞부분을 주세요. 한 데이터베이스에 둘 다 있을 수 있지만, 같은 표를 이어 쓸
   수는 없습니다.
5. 옛 표는 무슨 일이 있었는지 말할 수 있어야 하는 동안 둡니다. 이제 아무것도 그것을 읽지 않습니다.

새로 시작하는 것을 멈출 수 없다면 두 버전을 나란히 돌리세요. 새 버전이 새것을 받고, 옛 버전은 가진 것을 끝내기만 합니다.
