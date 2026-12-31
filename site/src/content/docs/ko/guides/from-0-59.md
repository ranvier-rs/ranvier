---
translates: 26246f9633bfb33aa6d04d37aaeb97180fab76ec
title: 0.59에서 마이그레이션하기
description: 이름이 바뀐 API, 달라진 동작, 그리고 아직 진행 중인 실행을 마무리하는 방법
---

0.60은 처음부터 새로 작성했습니다. 0.59와 같은 문제를 새로운 API로 해결합니다. 0.59의 타입과 매크로는 하나도 남아 있지 않고, 0.59의
저널도 읽을 수 없습니다. 따라서 의존성 버전만 올려서는 안 됩니다. 워크플로를 다시 작성하고(코드는 더 짧아집니다), 기존 실행이 먼저
끝나게 해야 합니다.

Rust 1.94가 필요하고, 저널을 보존하려면 PostgreSQL 15가 필요합니다. Redis 저장소는 없어졌습니다.

## 크레이트

| 0.59 | 0.60 |
|---|---|
| `ranvier-core`, `ranvier-runtime`, `ranvier-macros` | `ranvier`. 매크로는 없습니다 |
| feature `persistence-postgres`를 켠 `ranvier` | `postgres`를 켠 `ranvier` |
| `ranvier-http` | `ranvier-http`, 또는 `ranvier`의 feature `http`를 켜고 `ranvier::http` |
| `ranvier-openapi`, `ranvier-inspector`, `ranvier-observe`, `ranvier-audit` | 이름이 같습니다 |
| `ranvier-cli` | 이름이 같습니다. 0.60 CLI와 0.59 Inspector, 0.59 CLI와 0.60 Inspector는 함께 쓸 수 없습니다 |

`ranvier`는 `sqlx` 0.9를 사용합니다. 애플리케이션이 아직 0.8을 쓴다면, 런타임에 조합하는 SQL 쿼리를 `sqlx::AssertSqlSafe`로 감싸야
합니다.

## 이름이 바뀐 API

| 0.59 | 0.60 |
|---|---|
| `Transition`, `#[transition]` | 단계. `Cx<App>`와 앞 단계의 값을 받아 `Result<Out, Failure>`를 반환하는 async 함수입니다 |
| `Axon::new("order").then(…)` | `Flow::new("order").step("charge", charge)….build()`. `Workflow`를 반환합니다 |
| `Resources` | 여러분의 애플리케이션. 모든 단계가 `Cx`를 통해 접근합니다 |
| `Bus` | 없어졌습니다. 단계에 필요한 것은 입력값이나 애플리케이션에 있습니다 |
| `Outcome::Next(value)` | `Ok(value)` |
| `Outcome::Fault(error)` | `Err(Failure::refused(…))` 또는 [다른 `Failure`](/ko/start/#단계) |
| `Outcome::effect_unknown()` | `Err(Failure::unknown(…))` |
| `Outcome::Branch`, `branch` | [`choose`](/ko/guides/larger/#분기-고르기) |
| `Outcome::Jump` | 목록을 반복할 때는 `each`. 그 밖에는 단계에서 다음 실행을 시작합니다 |
| `Outcome::Emit` | 단계가 자기 트랜잭션에서 쓰는 행, 또는 [다른 워크플로](/ko/guides/larger/#하위-워크플로-시작하기) |
| `parallel` | `all`. 각 분기는 자기 타입을 가진 워크플로입니다 |
| `then_compensated(step, undo)`, `SagaPolicy` | `.step("charge", charge).undo(refund)`. 되돌리기는 항상 켜져 있습니다 |
| `then_with_retry`, `then_with_timeout` | `.retry(…)`, `.timeout(…)` |
| `with_dlq_policy`, sink | [보류된](/ko/guides/stopped/) 실행, 그리고 [알림을 보내는](/ko/guides/stopped/#알림-받기) 워크플로 |
| `execute(input, &resources, &mut bus)` | 러너가 있는 아무 프로세스에나 맡기려면 `client.start(…)`, 결과를 기다리려면 `local.run(…)` |
| `PersistenceStore` | `PgStore`나 `MemoryStore`. 모든 실행에 저널이 있습니다 |
| `StreamingAxon` | [스트림](/ko/guides/streams/). 앞뒤에 단계를 둘 수 있습니다 |
| `Schematic` | 워크플로 정의. `plans`와 `ranvier schematic diff`로 확인합니다 |

HTTP API는 다음과 같이 바뀌었습니다.

| 0.59 | 0.60 |
|---|---|
| `Ranvier::http().bind(…).get(path, axon)` | `Routes::new().get(path, handler)`와 `Server::bind(address, routes)` |
| 라우트마다 연결된 워크플로 | async 함수. 시작할 워크플로가 있으면 함수 안에서 시작합니다 |
| `RouteSpec` | `Route`. 무엇을 읽고 반환하는지는 핸들러의 시그니처가 정합니다 |
| `get_json_out`, `post_validated_json_out` 등 | `get`, `post` 등. `Json<T>`나 `Valid<Json<T>>`를 인자와 반환 타입으로 씁니다 |
| `AuthGuard`, `IamPolicy` | [직접 만든 추출기](/ko/guides/signing-in/). 사용자를 식별하는 핸들러 인자입니다 |
| `IdempotencyGuard` | [`Idempotency`](/ko/guides/twice/), 또는 간단히 실행의 ID |
| `ErrorBody` | `Problem`. 클라이언트가 옛 형식을 기대한다면 [레이어](/ko/guides/http/#핸들러는-함수입니다)로 옛 형식에 맞출 수 있습니다 |
| `layer`, `fallback_service` | `layer`, `service` |

## 달라진 동작

- **오류는 부수 효과가 일어났는지를 나타냅니다.** 0.59에서는 모든 fault가 앞 단계를 되돌렸지만, 이제는 거절만 되돌립니다. `Fault`를
  반환하던 곳을 하나씩 살펴보면서, 그래도 작업이 이미 일어났을 가능성이 있는지 확인하세요. 응답을 받지 못한 요청은
  `Failure::unknown`이고, 운영자가 결정합니다.
- **중간에 끊긴 단계를 자동으로 다시 실행하지 않습니다.** 두 번 실행해도 안전하면 `.repeatable()`을 붙이세요. 데이터베이스에만 쓰는
  단계라면 [`step_tx`](/ko/guides/database/#데이터베이스-단계)로 만드세요. 쓴 내용이 정확히 한 번만 반영됩니다.
- **되돌리기 함수는 단계의 입력값과 반환값을 받습니다.** 무엇을 되돌려야 하는지 직접 찾지 않아도 됩니다. 되돌리기 하나가 실패해도
  나머지는 모두 되돌리고, 그다음에 실행이 운영자를 기다립니다. 끝내지 못한 되돌리기 목록을 따로 확인할 필요 없이 `explain`이
  보여 줍니다.
- **단계는 앞 단계가 반환한 값만 받습니다.** 뒤 단계를 위해 `Bus`에 넣던 것은 이제 이 값에 담아야 합니다.
- **오류는 단순한 문자열입니다.** 프로그램이 경우를 구분해야 한다면 enum을 값으로 반환하고 `choose`로 분기하세요.
- **같은 ID로 두 번 시작해도 실행은 하나입니다.** 주문 번호처럼 업무 대상에 속한 ID를 사용하세요.
- **Inspector에는 항상 자격 증명이 필요합니다.** 자기 컴퓨터에서 실행할 때도 마찬가지입니다.

## 마이그레이션 순서

1. 워크플로를 다시 작성하고, 저널에 쓸 때마다 프로세스를 죽여 보는 방식으로 [테스트](/ko/guides/testing/)합니다.
   [시작하기](/ko/start/)에 결제가 있는 주문 예제가 있습니다. 0.59의 `saga-compensation` 예제에 해당합니다.
2. 라우트를 다시 작성합니다. 두 버전의 OpenAPI 문서를 비교하면 클라이언트에 영향을 주는 변경이 있는지 알 수 있습니다.
3. 기존 실행이 끝나게 합니다. 새 실행을 시작하지 말고, 남은 실행이 없을 때까지 0.59의 `ranvier ops open`으로 확인하세요. 운영자가
   필요한 실행은 이때 처리해야 합니다. 0.60에서는 보이지 않습니다.
4. 0.60을 배포합니다. 저널에는 0.59의 테이블과 겹치지 않는 테이블 접두사를 지정하세요. 두 저널을 한 데이터베이스에 둘 수는 있지만,
   0.60이 0.59의 테이블을 이어받을 수는 없습니다.
5. 이력이 필요한 동안에는 옛 테이블을 보관하세요. 이제 이 테이블을 읽는 프로그램은 없습니다.

새 실행을 멈출 수 없다면 두 버전을 나란히 운영하세요. 새로운 일은 모두 새 버전이 맡고, 옛 버전은 이미 시작한 실행만 마무리합니다.
