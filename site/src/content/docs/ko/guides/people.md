---
translates: a1669ff717a7f26d24b0ed631f1d474ce1710a8b
title: 누가 무엇을 할 수 있는지
description: 누가 시작하고 묻고 정하는지 말하고, tenant를 나누고, 사람을 대신합니다
sidebar:
  order: 7
---

Ranvier는 아무도 로그인시키지 않습니다. 그것은 애플리케이션이 하고([HTTP에서는 이렇게](/ko/guides/signing-in/) 합니다), 누구인지를
`Caller`로 말합니다. `client.by(caller)`로 하는 일은 모두 그 사람이 한 것이 되고, 저널에 그렇게 남습니다.

`Caller`에는 이름이 있고, 이름은 어디로 들어오든 같아야 합니다. tenant와 역할과 다른 claim을 가질 수 있고, 자동화된
도구(`agent`)일 수도 있습니다. 여기에 있는 것은 저널에 적힙니다. token을 넣지 마세요.

예제는 여러 회사의 급여를 바꿉니다.

```sh
head -c 32 /dev/urandom > payroll.key
PAYROLL_KEY=payroll.key cargo run -p example-payroll
```

## 누가 시작할 수 있는지

워크플로는 누가 어떤 값으로 자기를 시작할 수 있는지 스스로 말할 수 있습니다.

```rust title="examples/payroll/src/main.rs" items="change_salary"
/// It does not matter where the start comes from: this is asked every time.
fn change_salary() -> Workflow<Payroll, Change, Option<u32>> {
    let flow = Flow::new("change-salary").step("change", change);
    flow.build().allow(|caller, change| {
        caller.roles.iter().any(|role| role == "hr") && caller.subject != change.employee
    })
}
```

client가 시작하는 곳이면 어디서든 묻습니다. 화면이든 batch든 도구든 `client.restart`든 그렇습니다. 안 된다고 하면
`StartError::Forbidden`이 돌아오고 아무것도 쓰지 않습니다. 다음 때에는 묻지 않습니다.

- 다른 워크플로가 단계로 시작할 때. 그 워크플로를 시작할 수 있는 사람은 전부를 할 수 있습니다.
- [일정](/ko/guides/schedules/)이 시작할 때. 그때는 묻는 사람이 없고, 정의는 여러분의 것입니다.
- [`Action::Restart`](/ko/guides/stopped/#다시-하기). 실행을 다룰 수 있게 한 사람은 모두 다시 할 수 있습니다.

## tenant

tenant가 있는 호출자는 그 tenant에서 실행을 시작하고, 다른 tenant의 것은 찾지 못합니다. 없는 것과 똑같은 답을 받습니다. id만은
모두가 함께 씁니다. 다른 tenant에 그 id가 있으면 시작이 `IdTaken`이라고 합니다. 그러니 tenant가 준 id를 그대로 쓰지 말고 앞에
tenant를 붙이세요.

tenant가 없는 호출자는 모두 찾습니다. 운영하는 사람이라면 맞고, 말하기를 잊은 프로그램이라면 틀린 일입니다. `tenant_required()`를
쓰면 그런 호출은 오류가 되고, `across_tenants()`라고 말한 것만 됩니다.

```rust title="examples/payroll/src/main.rs" items="store clean_up"
/// Only what has the key can read an amount. And who forgets to say for which
/// company they ask gets an error, not all of them.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}

/// Deletes what ended long ago, as it is done once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

저장소를 여는 모든 프로세스에 이것을 두세요. tenant를 나누는 것은 Ranvier이고 데이터베이스가 아닙니다. 표를 읽을 수 있는 사람은
모두 봅니다.

## 사람을 대신하기

사람이 자기 자격 증명을 직접 가지고 오는 일은 드뭅니다. 보통은 웹 애플리케이션이 하나를 가지고 있고, 누구를 대신하는지
말합니다. `acting_for`는 둘로 `Caller`를 만듭니다.

```rust title="examples/payroll/src/main.rs" items="person"
/// The person in front of the web application, which has a credential of its
/// own. What it may do is in its configuration. Everything else comes with the
/// request, and gets no further than that.
fn person(name: &str, company: &str, roles: &[String]) -> Result<Caller> {
    let scope = Delegation::in_tenants(["red", "blue"]).roles(["hr"]);
    let desk = Caller::new("web-desk");
    Ok(desk.acting_for(&scope, name, Some(company), roles)?)
}
```

- `Delegation`은 그 자격 증명이 할 수 있는 일입니다. 어느 tenant를 대신하는지, 요청이 어떤 역할을 바랄 수 있는지입니다. 자격
  증명과 함께 보관하세요. 요청에서 와서는 안 됩니다.
- 그 밖의 역할은 빼고, 그 밖의 tenant는 오류입니다.
- 저널에는 두 이름이 다 있습니다. 사람의 이름과, `via`에 자격 증명의 이름입니다.
- tenant가 있는 자격 증명은 그 tenant를 벗어나지 못합니다. 사람을 대신하는 도구도 여전히 도구입니다. 제안하고, 승인하지
  않습니다.

### 승인

해가 될 수 있는 [결정](/ko/guides/stopped/#정하기)에는 둘째 사람이 필요합니다. 자격 증명이 대신하는 사람은 그 둘째 사람이 될 수
없습니다. `Delegation`이 `.approvals()`라고 말하면 될 수 있습니다.

**이것을 켜는 순간부터, 두 사람의 승인을 지키는 것은 상대편의 로그인입니다.** 그 자격 증명은 아무 이름이나 둘을 댈 수 있습니다.
사람마다 로그인시키고, 로그인하지 않고는 아무도 쓸 수 없는 애플리케이션에만 켜세요.
