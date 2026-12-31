---
translates: ba4b77f76bcb7927ea23393c8c656d8d679bf9b4
title: 감사 로그
description: 데이터베이스에 감사 로그를 남기고, 기록한 뒤로 아무도 바꾸지 않았음을 증명합니다
---

누가 실행을 시작했고 누가 결정했는지는 저널에 남지만, 실행을 보관하는 동안에만 남습니다. 어떤 기록은 몇 년 뒤에, 여러분을 그냥 믿어 주지
않는 감사인 같은 사람에게 보여 줄 수 있어야 합니다. 누가 누구에게 역할을 주었는지, 누가 서비스를 중지했는지, 누가 권한 없는 일을
시도했는지 같은 기록입니다. `ranvier-audit`는 이런 기록을 여러분의 테이블 옆에 있는 두 테이블에 보관하고, 그 뒤로 아무도 바꾸지 않았음을
증명합니다.

```rust title="examples/operate/src/main.rs" items="audit"
/// The log is stored next to the executions. Whoever has the key can seal, so keep the key out
/// of the database.
async fn audit(pool: PgPool) -> Result<Log> {
    let key = std::fs::read(std::env::var("AUDIT_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    Ok(Log::create(pool, "operate_example", Keys::new("2027", key)).await?)
}
```

키는 무작위 32바이트입니다. 키를 가진 사람은 누구나 유효한 봉인을 만들 수 있으므로, 데이터베이스 관리자가 읽을 수 없는 곳에 보관하세요.

## 기록하기

```rust title="examples/operate/src/main.rs" items="grant"
/// Gives somebody a role. The change and its log entry are committed together or not at all.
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

기록은 변경이 커밋될 때만 저장되며, 커밋되면 반드시 함께 저장됩니다. 트랜잭션이 있는 단계에서도 같은 방식으로 `log.record(&mut tx, …)`를 씁니다. 거부된
로그인처럼 트랜잭션이 없는 일에는 `log.write(entry)`를 쓰세요.

봉인된 기록은 여러분을 포함해 누구도 검사에 걸리지 않고는 지울 수 없습니다. 그러니 비밀번호나, 사람이 삭제해 달라고 요청할 수 있는 정보는
기록하지 마세요. 이름 대신 계정 ID를 기록하세요.

## 운영자 작업 감사하기

`Inspector::audited(log)`는 [운영 API](/ko/guides/operators/)로 들어오는, 무언가를 바꾸는 요청을 모두 기록합니다. 변경하기 전에 한 번,
결과와 함께 또 한 번 기록합니다. 권한이 없는 사람의 요청도 기록됩니다. 기록할 수 없으면 아무것도 바꾸지 않습니다. 이 기능에는
`ranvier-audit`의 `inspector` feature가 필요합니다.

```rust title="examples/operate/src/service.rs" items="serve"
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

애플리케이션이 `client.act` 같은 호출로 자기 코드에서 실행에 조치한다면, 그곳에서 직접 기록하세요.

## 무결성 검증하기

`log.run(stop)`은 새 기록을 10초마다 봉인합니다. 봉인에는 그 기록들의 다이제스트와 바로 앞 봉인의 코드(HMAC)가 들어가며, 봉인 자신의
코드는 키로 계산합니다. `log.check(&[])`는 전부 읽고, 바뀐 것이 있으면 보고합니다(빈 슬라이스는 anchor를 쓰지 않는다는 뜻입니다. 아래를
참고하세요).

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

운영자는 `/v1/audit/check`에서 같은 검사를 실행할 수 있고, `/v1/audit`에서 `target`, `subject`, `tenant`, `what`, `request`로 기록을 찾을
수 있습니다.

봉인 `archived_to`까지의 기록은 [파일](#오래된-기록-보관하기)로 옮겨져 있습니다. 그 파일은 `Keys::check_file`로 검증하세요.

이 검사를 정기적으로 실행하고, `broken`이 비어 있지 않거나 `open_since`(아직 봉인되지 않은 가장 오래된 기록이 쓰인 시각)가 너무 오래전이면
담당자에게 알리세요.

| 누군가가 | 알아낼 수 있는지 |
|---|---|
| 봉인된 기록을 고치거나 지움 | 예 |
| 봉인되기 전 10초 안에 그렇게 함 | 아니요 |
| 가장 최근 봉인들을 그 기록과 함께 지움 | anchor가 있을 때만 |
| 키까지 가지고 체인 전체를 새로 만듦 | anchor가 있을 때만 |
| 사실이 아닌 기록을 남김 | 아니요 |

`Anchor`는 봉인의 사본을 다른 곳에 둡니다. 객체를 지울 수 없는 스토리지 버킷이나 다른 회사입니다. anchor에 있는 봉인을 `check`에
넘기세요.

애초에 변조를 어렵게 하려면 서비스가 추가만 할 수 있게 하세요. `record`와 `write`에는 그것으로 충분합니다. 봉인하는 프로세스에는 두 테이블
모두에 대한 `SELECT`, `UPDATE`, `INSERT` 권한이 필요합니다.

```sql
GRANT INSERT ON shop_audit TO shop_service;
```

서비스가 테이블을 만들면 안 된다면 `Log::schema_sql("shop")`이 테이블을 만드는 SQL을 반환합니다.

## 오래된 기록 보관하기

`archive`는 지정한 기간보다 오래된 기록을 봉인마다 파일 하나로 묶어 여러분의 함수에 넘기고, 그 함수가 `Ok`를 반환하면, 즉 파일이 안전하게
저장되었으면 데이터베이스에서 지웁니다. 봉인은 데이터베이스에 남습니다.

```rust title="examples/operate/src/main.rs" items="archive"
/// Archives entries older than a year into files. Returns how many there were.
async fn archive(log: &Log, folder: &str) -> Result<u32> {
    let year = Duration::from_secs(365 * 24 * 3600);
    let keep = async |file: File| {
        let path = Path::new(folder).join(&file.name);
        // Once this returns `Ok`, the entries are deleted. The file has to be safely stored by then.
        let mut to = tokio::fs::File::create(path).await?;
        to.write_all(&file.content).await?;
        Ok(to.sync_all().await?)
    };
    Ok(log.archive(year, keep).await?)
}
```

파일은 한 줄에 JSON 객체 하나씩이고, 첫 줄이 봉인입니다. 몇 년 뒤에도 `Keys::check_file`로 데이터베이스 없이 파일을 검증할 수 있습니다.

새 봉인에는 새 키를 씁니다: `Keys::new("2028", new).with("2027", old)`. 이전 키는 그 키로 봉인한 파일을 보관하는 동안 함께 보관하세요.
