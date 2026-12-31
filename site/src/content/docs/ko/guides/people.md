---
translates: 19a3bd9dcfb4f060cb830b8608e8560eb11f5a80
title: 권한과 테넌트
description: 실행을 시작하고 조회하고 승인할 수 있는 사람을 정하고, 테넌트를 나누고, 사용자를 대신해 요청합니다
---

Ranvier는 사용자를 인증하지 않습니다. 인증은 애플리케이션이 하고([HTTP에서는 이렇게](/ko/guides/signing-in/) 합니다), 그
사용자가 누구인지를 `Caller`로 Ranvier에 알려 줍니다. `client.by(caller)`로 하는 일은 모두 그 호출자가 한 일이 되고, 저널에도
그 이름으로 기록됩니다.

`Caller`에는 이름(`subject`)이 있습니다. 같은 사용자라면 어떤 경로로 접속하든 이름이 같아야 합니다. 테넌트, 역할, 그 밖의
클레임(claim)을 담을 수 있고, 자동화 도구(`agent`)임을 나타낼 수도 있습니다. `Caller`의 내용은 모두 저널에 평문으로
기록되므로 토큰은 절대 넣지 마세요.

예제는 여러 회사의 급여를 변경합니다.

```sh
head -c 32 /dev/urandom > payroll.key
PAYROLL_KEY=payroll.key cargo run -p example-payroll
```

## 워크플로를 시작할 수 있는 사람

워크플로는 누가 어떤 입력으로 자신을 시작할 수 있는지 직접 정할 수 있습니다.

```rust title="examples/payroll/src/main.rs" items="change_salary"
/// This check runs on every start, no matter where it comes from.
fn change_salary() -> Workflow<Payroll, Change, Option<u32>> {
    let flow = Flow::new("change-salary").step("change", change);
    flow.build().allow(|caller, change| {
        caller.roles.iter().any(|role| role == "hr") && caller.subject != change.employee
    })
}
```

이 검사는 클라이언트가 워크플로를 시작하는 모든 곳에서 실행됩니다. 웹 화면이든 배치 작업이든 도구든 `client.restart`든
마찬가지입니다. 검사 결과가 `false`이면 `StartError::Forbidden`이 반환되고 아무것도 기록되지 않습니다. 다음 경우에는 검사하지
않습니다.

- 다른 워크플로가 자신의 단계로 시작할 때: 바깥 워크플로를 시작할 수 있는 사람은 그 워크플로 전체를 실행할 수 있습니다.
- [스케줄](/ko/guides/schedules/)이 시작할 때: 검사할 호출자가 없고, 스케줄은 여러분의 코드에서 정의합니다.
- [`Action::Restart`](/ko/guides/stopped/#실행-다시-시작하기)로 다시 시작할 때: 실행을 다룰 수 있도록 허용한 사람은 누구나 어떤 실행이든
  다시 시작할 수 있습니다.

## 테넌트

테넌트가 있는 호출자는 그 테넌트 안에서 실행을 시작하고, 다른 테넌트의 실행은 볼 수 없습니다. 그 호출자에게 다른 테넌트의
실행은 없는 것과 같습니다. 실행 ID만은 모든 테넌트가 함께 씁니다. 다른 테넌트가 이미 쓰는 ID로 시작하면 `IdTaken`이
반환됩니다. 그러니 테넌트가 넘겨준 ID를 그대로 쓰지 말고 앞에 테넌트를 접두사로 붙이세요.

테넌트가 없는 호출자는 모든 테넌트의 실행을 봅니다. 운영자라면 괜찮지만, 테넌트 지정을 빠뜨린 프로그램이라면 문제가
됩니다. `tenant_required()`를 설정하면 그런 호출은 오류가 되고, `across_tenants()`를 호출한 경우에만 허용됩니다.

```rust title="examples/payroll/src/main.rs" items="store clean_up"
/// Only a process with the key can read an amount. A caller that forgets to name
/// the company gets an error, not the data of all companies.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}

/// Deletes executions that ended long ago. Call it once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

저장소를 여는 모든 프로세스에 이 설정을 넣으세요. 테넌트를 나누는 것은 데이터베이스가 아니라 Ranvier입니다. 테이블을 직접
읽을 수 있는 사람은 모든 테넌트의 데이터를 볼 수 있습니다.

## 사용자를 대신해 요청하기

사용자가 Ranvier에 쓸 자격 증명을 직접 가지고 있는 경우는 드뭅니다. 보통은 웹 애플리케이션이 자격 증명을 가지고 있고, 누구를
대신해 요청하는지 Ranvier에 알려 줍니다. `acting_for`는 이 두 가지로 `Caller`를 만듭니다.

```rust title="examples/payroll/src/main.rs" items="person"
/// The person who uses the web application. The application has a credential of its
/// own, and its configuration says what it may do. Everything else comes with the
/// request, and cannot exceed those permissions.
fn person(name: &str, company: &str, roles: &[String]) -> Result<Caller> {
    let scope = Delegation::in_tenants(["red", "blue"]).roles(["hr"]);
    let desk = Caller::new("web-desk");
    Ok(desk.acting_for(&scope, name, Some(company), roles)?)
}
```

- `Delegation`은 그 자격 증명에 허용된 범위입니다. 어느 테넌트에서 대신 요청할 수 있는지, 요청이 어떤 역할을 요구할 수
  있는지를 정합니다. 자격 증명과 함께 보관하고, 절대 요청에서 받지 마세요.
- 범위 밖의 역할을 요구하면 그 역할은 빠집니다. 범위 밖의 테넌트는 오류입니다.
- 저널에는 두 이름이 모두 기록됩니다. 사용자의 이름과, `via`에 자격 증명의 이름입니다.
- 테넌트가 있는 자격 증명은 그 테넌트 밖에서 요청할 수 없습니다. 사용자를 대신하는 자동화 도구도 여전히 자동화 도구입니다.
  제안은 할 수 있지만 승인은 할 수 없습니다.

### 승인

부수 효과(결제, 메일 발송처럼 저널 밖에서 일어나는 일)를 되풀이하거나 남길 수 있는 [결정](/ko/guides/stopped/#보류된-단계-결정하기)에는
두 번째 사람의 승인이 필요합니다. 자격 증명이 대신하는 사용자는 그 두 번째 사람이 될 수 없습니다. 단, 그 자격 증명의
`Delegation`에서 `.approvals()`를 호출했다면 될 수 있습니다.

**이 설정을 켜면, 서로 다른 두 사람이 동의했다는 것을 보장하는 것은 애플리케이션의 로그인뿐입니다.** 그 자격 증명으로는 아무
사용자 이름이나 둘을 댈 수 있기 때문입니다. 모든 사용자를 각자 로그인시키고, 로그인하지 않으면 아무도 쓸 수 없는
애플리케이션에만 켜세요.
