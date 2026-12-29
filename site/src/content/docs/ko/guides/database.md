---
translates: 2727158d41b98e5912d97c57ec44dbd4ef2e0833
title: 데이터베이스에 두는 실행
description: 저널을 PostgreSQL에 두고, 내 트랜잭션에서 실행을 시작하고, 화면에 보입니다
sidebar:
  order: 2
---

`PgStore`를 쓰면 저널이 여러분의 PostgreSQL(15 이상)에, 여러분의 표 옆에 있습니다. 실행은 프로세스보다 오래 살고, runner가 있는
프로세스면 어느 것이든 이어서 합니다.

예제는 알림을 webhook으로 보내고, webhook이 받지 않으면 파일에 적습니다.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
export WEBHOOK=http://localhost:8080/alerts
cargo run -p example-alert-delivery -- disk "The disk is full"
```

`ranvier`의 feature `postgres`가 필요합니다.

## 표

`PgStore::create(pool, "alert")`는 표가 없으면 만들고, `PgStore::open`은 있는지만 봅니다. 서비스가 표를 만들면 안 되면
`open`을 쓰세요. 둘째 인자는 표 이름의 앞부분입니다. 여기서는 `alert_execution` 같은 이름이 됩니다. `ops.alert`처럼 schema를
넣을 수 있습니다.

## 내 트랜잭션에서 시작하기

실행은 흔히 내 표의 한 행에 딸려 있습니다. 실행 없는 주문도, 주문 없는 실행도 없어야 합니다. `start_in`은 여러분의 트랜잭션
안에서 실행을 시작합니다. 트랜잭션이 취소되면 실행도 없던 것이 됩니다.

```rust title="examples/alert-delivery/src/main.rs" items="raise"
/// Raises an alert, unless its rule did so in the last five minutes. The two
/// are one transaction: no alert is lost or raised twice, whenever the process
/// dies. Gives the id of the execution.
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

`wake`는 runner들에게 바로 알립니다. 부르지 않아도 5초 안에 어느 runner가 찾습니다.

## 어떻게 되었는지 말하기

webhook은 데이터베이스 밖에 있으므로 알림이 어떻게 되었는지를 단계가 말해야 합니다. HTTP에서는 이렇게 합니다.

```rust title="examples/alert-delivery/src/main.rs" items="send"
/// Gives what proves that the alert arrived.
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

- 연결되지 않았다: 보내지 않았으므로 다시 보내도 된다.
- 답이 없다: 도착했을지도 모른다. 사람이 정하고, 아무도 알림을 두 번 받지 않는다.
- 429나 503에 `Retry-After`가 있다: `Failure::later`가 서버가 바라는 만큼 기다린다.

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

`or_else`는 단계가 거절되었을 때만 대신 합니다. 일어났는지 모를 때는 하지 않습니다.

## 돌리기

서비스의 프로세스마다 runner가 하나면 됩니다. 하나가 죽으면 30초 뒤에 다른 것이 그 실행들을 넘겨받습니다.

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// A real one runs in every process of the service until that ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook does not hold up the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

`run`은 언제 멈출지 말하는 future를 받습니다. 그때가 되면 하던 단계를 마치고 실행들을 돌려놓아서, 다른 프로세스가 바로 이어서
합니다.

## 보이기

실행마다 행이 하나 있습니다. 읽어도 되고, 여러분의 표와 join해도 됩니다.

```rust title="examples/alert-delivery/src/main.rs" items="latest"
/// What a screen shows: the rows of the executions are for the application to
/// read, so that nothing has to be copied.
async fn latest(pool: &PgPool) -> sqlx::Result<Vec<(String, String, Option<String>)>> {
    sqlx::query_as(
        "SELECT id, state, reason FROM alert_execution
         WHERE workflow = 'alert-delivery' ORDER BY started_at DESC LIMIT 20",
    )
    .fetch_all(pool)
    .await
}
```

읽기만 하세요. 실행을 바꾸는 일은 모두 `Client`로 합니다. [실행이 멈췄을 때](/ko/guides/stopped/)에 있습니다.

## 지우기

실행은 지울 때까지 남습니다. 워크플로마다 이따금 지우세요.

```rust title="examples/payroll/src/main.rs" items="clean_up"
/// Deletes what ended long ago, as it is done once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

단계가 기다렸던 다른 실행도 함께 지웁니다. 끝나지 않은 실행과, 사람이 답 없이 정한 뒤에 답이 온 실행은 남습니다. 뒤의 것은 먼저
살펴보세요. 지운 id로 다시 시작하면 새 실행이 됩니다. 그러니 누가 시작을 되풀이할 수 있는 시간보다 오래 두세요.

## 데이터베이스에서 하는 단계

단계의 효과가 SQL이면 `step` 대신 `step_tx`를 씁니다. 함수는 트랜잭션을 받고, Ranvier가 그것을 저널과 함께 확정합니다. 프로세스가
언제 죽든 효과는 정확히 한 번 있습니다. 그 안에서 `COMMIT`이나 `ROLLBACK`을 보내지 마세요. `undo_tx`는 되돌리기에 쓰는 같은
것이고, `repeat_tx`는 긴 일을 짧은 트랜잭션 여럿으로 나눕니다. 둘 다 [밤마다 하는 일](/ko/guides/schedules/)에 있습니다.
