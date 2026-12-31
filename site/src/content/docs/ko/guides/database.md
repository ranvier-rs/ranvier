---
translates: 29266516465b1d054e95588a5999c02d1d24bbf2
title: PostgreSQL에 실행 저장하기
description: 저널을 PostgreSQL에 저장하고, 애플리케이션의 트랜잭션 안에서 실행을 시작하고, 실행을 직접 조회합니다
---

`PgStore`를 쓰면 저널이 여러분의 PostgreSQL 데이터베이스(버전 15 이상)에, 애플리케이션 테이블과 나란히 저장됩니다.
실행은 프로세스가 끝나도 남아 있고, 러너(`Runner`)를 실행하는 프로세스라면 어느 것이든 그 실행을 이어서 진행합니다.

예제는 알림을 웹훅으로 보내고, 웹훅이 받아 주지 않으면 알림을 파일에 기록합니다.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
export WEBHOOK=http://localhost:8080/alerts
cargo run -p example-alert-delivery -- disk "The disk is full"
```

`ranvier` 크레이트의 `postgres` Cargo feature가 필요합니다.

## 테이블 만들기

`PgStore::create(pool, "alert")`는 테이블이 없으면 만들고, `PgStore::open`은 테이블이 있는지만 확인합니다. 서비스에
테이블을 만들 권한이 없다면 `open`을 쓰세요. 두 번째 인자는 테이블 이름의 접두사로, `alert_execution` 같은 이름이
됩니다. `ops.alert`처럼 스키마를 넣을 수도 있습니다.

## 애플리케이션의 트랜잭션 안에서 시작하기

실행은 흔히 애플리케이션 테이블의 한 행과 짝을 이룹니다. 실행 없는 주문도, 주문 없는 실행도 있어서는 안 됩니다.
`start_in`은 여러분의 트랜잭션 안에서 실행을 시작합니다. 트랜잭션이 롤백되면 실행도 처음부터 없었던 것이 됩니다.

```rust title="examples/alert-delivery/src/main.rs" items="raise"
/// Raises an alert, unless its rule did so in the last five minutes. Both happen
/// in one transaction: no alert is lost or raised twice, no matter when the
/// process dies. Returns the id of the execution.
async fn raise(pool: &PgPool, client: &Client<PgStore>, alert: &Alert) -> Result<Option<String>> {
    let mut tx = pool.begin().await?;
    let raised: Option<i64> = sqlx::query_scalar(
        "INSERT INTO alert_cooldown AS last VALUES ($1, now())
         ON CONFLICT (rule) DO UPDATE SET raised_at = now()
         WHERE last.raised_at < now() - interval '5 minutes'
         RETURNING (extract(epoch FROM raised_at) * 1000)::int8",
    )
    .bind(&alert.rule)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(raised) = raised else {
        return Ok(None);
    };
    let id = format!("{}-{raised}", alert.rule);
    client
        .start_in(&mut tx, &alert_delivery(), &id, alert)
        .await?;
    tx.commit().await?;
    client.wake(&id).await;
    Ok(Some(id))
}
```

`wake`는 러너들에게 바로 알립니다. 호출하지 않아도 5초 안에 러너 하나가 실행을 찾아냅니다.

## 단계의 결과 알리기

웹훅은 데이터베이스 밖에 있으므로, 알림이 어떻게 되었는지는 단계가 직접 알려야 합니다. HTTP에서는 이렇게 합니다.

```rust title="examples/alert-delivery/src/main.rs" items="send"
/// Returns the proof that the alert arrived.
async fn send(cx: Cx<App>, alert: Alert) -> std::result::Result<String, Failure> {
    let request = cx
        .http
        .post(&cx.webhook)
        .header("idempotency-key", cx.idempotency_key())
        .body(alert.text);
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) if error.is_builder() => return Err(Failure::refused("no such address")),
        Err(error) if error.is_connect() => return Err(Failure::temporary("no connection")),
        // It was sent, so it may have arrived.
        Err(_) => return Err(Failure::unknown("there was no answer")),
    };
    let after = response.headers().get(RETRY_AFTER);
    let after = after.and_then(|after| after.to_str().ok()?.parse().ok());
    let status = response.status().as_u16();
    let answer = format!("HTTP {status}");
    match (status, after) {
        (200..300, _) => Ok(answer),
        (429 | 503, Some(seconds)) => Err(Failure::later(answer, Duration::from_secs(seconds))),
        (429 | 500.., _) => Err(Failure::temporary(answer)),
        _ => Err(Failure::refused(answer)),
    }
}
```

- 연결 실패(`Failure::temporary`): 알림을 보내지 않았으므로 다시 보내도 안전합니다.
- 응답 없음(`Failure::unknown`): 알림이 도착했을 수도 있습니다. 운영자가 결정하므로 누구도 알림을 두 번 받지 않습니다.
- `Retry-After`가 있는 429나 503: `Failure::later`가 서버가 요청한 시간만큼 기다립니다.

```rust title="examples/alert-delivery/src/main.rs" items="alert_delivery"
fn alert_delivery() -> Workflow<App, Alert, String> {
    Flow::new("alert-delivery")
        .step("send", send)
        .retry(Retry::attempts(3).doubling(Duration::from_secs(1), Duration::from_secs(60)))
        .timeout(Duration::from_secs(30))
        .or_else("write", write)
        .build()
}
```

`or_else`는 단계가 거절되었을 때만 대신 실행됩니다. 부수 효과가 일어났는지 아무도 모를 때는 실행되지 않습니다.

## 러너 실행하기

서비스의 프로세스마다 러너가 하나씩 있으면 됩니다. 프로세스 하나가 비정상 종료되면 30초 뒤에 다른 러너가 그
실행들을 넘겨받습니다.

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// In production, a runner runs in every process of the service until the process ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook must not block the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

`run`은 러너가 멈출 때가 되면 완료되는 future를 받습니다. 그때 러너는 진행 중인 단계를 마치고 실행들을 반납하므로,
다른 프로세스가 곧바로 이어서 진행할 수 있습니다.

## 실행 조회하기

실행마다 행이 하나 있습니다. 이 행을 읽을 수도 있고, 애플리케이션 테이블과 조인할 수도 있습니다.

```rust title="examples/alert-delivery/src/main.rs" items="latest"
/// What a web page shows. The application may read the rows of the executions
/// directly, so it does not have to copy anything.
async fn latest(pool: &PgPool) -> sqlx::Result<Vec<(String, String, Option<String>)>> {
    sqlx::query_as(
        "SELECT id, state, reason FROM alert_execution
         WHERE workflow = 'alert-delivery' ORDER BY started_at DESC LIMIT 20",
    )
    .fetch_all(pool)
    .await
}
```

이 행은 읽기만 하세요. 실행을 바꾸는 일은 모두 `Client`로 합니다. [멈춘 실행 처리하기](/ko/guides/stopped/)를
참고하세요.

## 오래된 실행 삭제하기

실행은 삭제할 때까지 남아 있습니다. 워크플로마다 오래된 실행을 주기적으로 삭제하세요.

```rust title="examples/payroll/src/main.rs" items="clean_up"
/// Deletes executions that ended long ago. Call it once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

단계가 기다렸던 하위 실행도 함께 삭제됩니다. 끝나지 않은 실행과, 결과를 기다리지 않고 단계를 처리한 뒤에 그 결과가 늦게
도착한 실행은 남습니다. 뒤의 경우는 먼저 살펴보세요. 삭제된 ID로 다시 시작하면 새 실행이 됩니다. 그러니 호출자가 같은 시작
요청을 되풀이할 수 있는 기간보다 오래 보관하세요.

## 데이터베이스 단계

단계의 부수 효과가 SQL이라면 `step` 대신 `step_tx`를 씁니다. 단계 함수는 트랜잭션을 받고, Ranvier가 그 트랜잭션을
저널과 함께 커밋합니다. 프로세스가 언제 비정상 종료되든 변경은 정확히 한 번 반영됩니다. 그 안에서 `COMMIT`이나
`ROLLBACK`을 직접 실행하지 마세요. 그렇게 한 단계는 운영자가 결정할 때까지 보류됩니다. `undo_tx`는 되돌리기에서 같은
일을 하고, `repeat_tx`는 긴 작업을 짧은 트랜잭션 여러 개로 나눕니다. `repeat_tx`를 쓰는 예는
[야간 작업](/ko/guides/schedules/)에 있습니다.
