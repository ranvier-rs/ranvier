---
translates: 5b7a09623bde943ec658939fedfa19e89bddb865
title: 누가 무엇을 했는지
description: 데이터베이스의 감사 log와, 그 뒤로 아무도 고치지 않았다는 증명
sidebar:
  order: 15
---

누가 무엇을 시작하고 정했는지는 실행을 두는 동안 저널에 있습니다. 어떤 것은 몇 년 뒤에, 여러분을 믿지 않는 사람에게 보여야 합니다. 누가
누구에게 역할을 주었는지, 누가 서비스를 세웠는지, 누가 해 보았지만 권한이 없었는지입니다. `ranvier-audit`는 이것을 여러분의 표 옆에 표
둘로 두고, 그 뒤로 아무도 고치지 않았음을 증명합니다.

```rust title="examples/operate/src/main.rs" items="audit"
/// Next to the executions. Whoever has the key can seal, so the database must not have it.
async fn audit(pool: PgPool) -> Result<Log> {
    let key = std::fs::read(std::env::var("AUDIT_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    Ok(Log::create(pool, "operate_example", Keys::new("2027", key)).await?)
}
```

열쇠는 무작위 32바이트입니다. 열쇠가 있는 사람은 증명을 만들 수 있으므로, 데이터베이스를 관리하는 사람이 읽을 수 없는 곳에 두세요.

## 적기

```rust title="examples/operate/src/main.rs" items="grant"
/// Gives somebody a role. The change and the entry about it are there together or not at all.
async fn grant(pool: &PgPool, log: &Log, by: &Caller, name: &str, role: &str) -> Result {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO operate_example_role (name, role) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET role = excluded.role",
    )
    .bind(name)
    .bind(role)
    .execute(&mut *tx)
    .await?;
    let entry = Entry::new(by, "role.grant")
        .on(format!("person/{name}"))
        .detail(json!({"role": role}));
    log.record(&mut tx, entry).await?;
    tx.commit().await?;
    Ok(())
}
```

변경이 있으면 기록도 있습니다. 트랜잭션이 있는 단계에서도 같습니다: `log.record(&mut tx, …)`. 거절된 로그인처럼 트랜잭션이 없는 일에는
`log.write(entry)`가 있습니다.

적은 것은 아무도, 여러분도 다시 빼지 못합니다. 비밀번호나, 사람이 지워 달라고 할 수 있는 것을 넣지 마세요. 이름 대신 계정의 id를
적으세요.

## 운영하는 사람이 하는 일

`Inspector::audited(log)`는 [운영 API](/ko/guides/operators/)에서 무엇을 바꾸려는 요청을 모두 적습니다. 하기 전에 한 번, 어떻게 되었는지를
또 한 번 적습니다. 권한이 없는 사람의 요청도 있습니다. 적을 수 없으면 아무것도 바꾸지 않습니다. `ranvier-audit`의 feature
`inspector`가 필요합니다.

```rust title="examples/operate/src/service.rs" items="serve"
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

애플리케이션이 자기 코드에서 `client.act` 등으로 정한다면 거기에서 직접 적으세요.

## 증명

`log.run(stop)`은 새 기록을 10초마다 봉합니다. 봉인에는 기록들의 digest와 앞 봉인의 코드가 있고, 열쇠로 서명합니다.
`log.check(&[])`는 모두 읽고 그대로가 아닌 것을 말합니다.

```sh
cargo run -p example-operate -- audit
```

```json
{
  "seals": 2,
  "entries": 4,
  "archived_to": null,
  "open": 0,
  "open_since": null,
  "broken": []
}
```

운영하는 사람은 `/v1/audit/check`에서 같은 것을 물을 수 있고, `/v1/audit`에서 `target`, `subject`, `tenant`, `what`, `request`로 기록을
찾을 수 있습니다.

`archived_to`까지의 봉인에 든 기록은 [파일](#보관하기)에 있습니다. 그것은 `Keys::check_file`로 확인하세요.

이것을 정기적으로 하고, `broken`이 비어 있지 않거나 `open_since`가 오래되었으면 누군가에게 알리세요.

| 누가 | 알 수 있나 |
|---|---|
| 봉한 기록을 고치거나 지운다 | 그렇다 |
| 봉하기 전 10초 안에 그렇게 한다 | 아니다 |
| 마지막 봉인들을 그 기록과 함께 지운다 | anchor가 있을 때만 |
| 열쇠까지 가지고 모두 새로 만든다 | anchor가 있을 때만 |
| 사실이 아닌 기록을 적는다 | 아니다 |

`Anchor`는 봉인을 다른 곳에 둡니다. 지울 수 없는 bucket이나 다른 회사입니다. 거기에 있는 것을 `check`에 주세요.

처음부터 어렵게 하려면 서비스가 더하기만 할 수 있게 하세요. `record`와 `write`에는 이것으로 충분합니다. 봉하는 프로세스에는 두 표에
`SELECT`, `UPDATE`, `INSERT`가 필요합니다.

```sql
GRANT INSERT ON shop_audit TO shop_service;
```

서비스가 표를 만들면 안 된다면 `Log::schema_sql("shop")`이 그 SQL입니다.

## 보관하기

`archive`는 말한 것보다 오래된 기록을 봉인마다 파일 하나로 여러분의 함수에 주고, 함수가 파일이 안전하다고 하면 지웁니다. 봉인은
데이터베이스에 남습니다.

```rust title="examples/operate/src/main.rs" items="archive"
/// Puts what is older than a year into files. Gives how many that were.
async fn archive(log: &Log, folder: &str) -> Result<u32> {
    let year = Duration::from_secs(365 * 24 * 3600);
    let keep = async |file: File| {
        let path = Path::new(folder).join(&file.name);
        // Once this is `Ok` the entries are deleted. The file has to be safe by then.
        let mut to = tokio::fs::File::create(path).await?;
        to.write_all(&file.content).await?;
        Ok(to.sync_all().await?)
    };
    Ok(log.archive(year, keep).await?)
}
```

파일은 한 줄에 JSON 하나이고 봉인이 첫 줄입니다. 몇 년 뒤에도 `Keys::check_file`이 데이터베이스 없이 그대로인지 말해 줍니다.

새 열쇠는 새 봉인을 위한 것입니다: `Keys::new("2028", new).with("2027", old)`. 옛 열쇠는 파일을 두는 동안 함께 두세요.
