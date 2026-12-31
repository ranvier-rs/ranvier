---
translates: f5dce890c4f672473bf5a7a476f10f21ed60853b
title: 스케줄로 워크플로 실행하기
description: 프로세스가 몇 개이든, 정해진 시각마다 워크플로를 꼭 한 번 시작합니다
---

스케줄은 정해진 시각에 워크플로를 시작합니다. 예제는 매일 밤 오래된 센서 측정값을 요약합니다. 하루에 요약 행 하나를 남기고
측정값은 삭제합니다.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
cargo run -p example-retention
```

`ranvier`의 Cargo feature `schedule`이 필요하고, 데이터베이스 안에서 실행하는 단계에는 `postgres` feature도 필요합니다.

## 스케줄 정의하기

```rust title="examples/retention/src/main.rs" items="nightly runner"
/// Ten past midnight in Seoul.
fn nightly() -> Schedule {
    Schedule::cron("nightly", "10 0 * * *", "Asia/Seoul")
}

/// In production, a runner runs in every process of the service until the process
/// ends. However many there are, each night is processed once.
fn runner(client: &Client<PgStore>) -> Runner<PgStore, ()> {
    let flows = Flows::new().with(retention());
    let flows = flows.schedule(nightly(), &retention(), |tick| Night { time: tick.local });
    Runner::new(client, (), flows)
}
```

- 시각은 cron 표현식으로 적습니다. 분, 시, 일, 월, 요일 순서입니다. 일과 요일을 모두 지정하면 둘 중 하나만 맞아도 실행됩니다.
- 시각은 지정한 시간대의 현지 시각입니다. Ranvier는 시스템의 시간대 데이터를 사용합니다. 최소 구성의 컨테이너처럼 시스템에
  데이터가 없으면 Ranvier에 내장된 데이터를 사용합니다.
- 입력은 현재 시계가 아니라 예정된 시각으로 만듭니다. 자정에 프로세스가 내려가 있다가 6시에 다시 올라와도, 작업은 어느 날 밤의
  작업인지 알 수 있습니다.

서비스의 모든 프로세스가 같은 스케줄을 등록하지만, 예정된 시각 하나에는 실행이 하나만 시작됩니다. 실행 ID는
`~nightly@2027-01-30T15:10:00Z`처럼 스케줄 이름과 시각으로 만들므로, 다른 실행과 똑같이 찾아볼 수 있습니다.

스케줄의 이름을 바꾸지 마세요. 이름이 다르면 다른 스케줄이 됩니다. 이름을 바꿨다면 기존 스케줄을 [삭제하세요](#스케줄-보류하기와-삭제하기).

## 스케줄이 실행하는 워크플로

```rust title="examples/retention/src/main.rs" items="Night sum_up"
#[derive(Clone, Serialize, Deserialize)]
struct Night {
    /// The scheduled time, such as `2027-01-31T00:10:00+09:00`.
    time: String,
}

/// One round: deletes some old readings and adds them to the totals of their days.
/// `before` is how many were deleted in the previous rounds.
async fn sum_up(
    _: Cx<()>,
    mut tx: Tx,
    night: Night,
    before: Option<i64>,
) -> std::result::Result<Round<i64, i64>, Failure> {
    let gone: i64 = sqlx::query_scalar(
        "WITH gone AS (
           DELETE FROM reading WHERE id IN (
             SELECT id FROM reading WHERE taken_at < $1::timestamptz - interval '30 days'
             ORDER BY taken_at LIMIT $2)
           RETURNING sensor, (taken_at AT TIME ZONE 'Asia/Seoul')::date AS day, value),
         kept AS (
           INSERT INTO reading_daily AS daily
           SELECT sensor, day, count(*), sum(value)::int8 FROM gone GROUP BY sensor, day
           ON CONFLICT (sensor, day) DO UPDATE
           SET readings = daily.readings + excluded.readings, total = daily.total + excluded.total)
         SELECT count(*) FROM gone",
    )
    .bind(night.time)
    .bind(ROUND)
    .fetch_one(&mut *tx)
    .await
    .map_err(Failure::database)?;
    let all = before.unwrap_or(0) + gone;
    Ok(match gone {
        ROUND => Round::More(all),
        _ => Round::Done(all),
    })
}
```

`repeat_tx` 단계입니다. `Round::Done`을 반환할 때까지 짧은 트랜잭션을 하나씩 반복합니다. `Round::More`에 담아 반환한 값은 같은
트랜잭션 안에서 저장되고 다음 라운드로 전달됩니다. 프로세스가 죽으면 다른 러너(`Runner`)가 다음 라운드부터 이어 가며, 측정값을 두
번 세지 않습니다.

```rust title="examples/retention/src/main.rs" items="note retention"
/// Records that the night was processed.
async fn note(cx: Cx<()>, mut tx: Tx, readings: i64) -> std::result::Result<i64, Failure> {
    let night: Night = cx
        .input()
        .map_err(|error| Failure::refused(error.to_string()))?;
    sqlx::query("INSERT INTO retention_log VALUES ($1::timestamptz, $2)")
        .bind(night.time)
        .bind(readings)
        .execute(&mut *tx)
        .await
        .map_err(Failure::database)?;
    Ok(readings)
}

fn retention() -> Workflow<(), Night, i64> {
    Flow::new("retention")
        .repeat_tx("sum-up", sum_up)
        .retry(Retry::attempts(5).doubling(Duration::from_secs(10), Duration::from_secs(600)))
        .step_tx("note", note)
        .build()
}
```

`step_tx`는 단계를 트랜잭션 하나로 실행합니다. 데이터베이스 오류에는 `Failure::database`를 쓰세요. 트랜잭션이 롤백되므로 단계를
안전하게 재시도할 수 있습니다.

## 서머타임

시와 분이 정해진 스케줄은 하루에 한 번 실행됩니다. 서머타임(DST)이 시작하거나 끝나는 두 날에도 마찬가지입니다. 서머타임이 시작해
예정된 시각이 사라지면 그 구간 바로 뒤에 실행되고, 서머타임이 끝나 같은 시각이 두 번 오면 첫 번째에 실행됩니다. `*/10 * * * *`처럼
일정한 간격으로 도는 스케줄은 실제로 흐른 시간을 따릅니다.

## 겹치는 실행과 놓친 실행

| 상황 | 기본값 | 다른 선택 |
|---|---|---|
| 이전 실행이 아직 끝나지 않음 | `Overlap::Skip`: 새 실행을 시작하지 않고, 건너뛴 횟수를 `skipped`에 셈 | `Overlap::Start`: 이전 실행과 나란히 새 실행을 시작함 |
| 실행 중인 프로세스가 없었거나, 저장소가 새 실행을 받지 않았음 | `Missed::Last`: 놓친 시각 가운데 가장 최근 것을 늦게라도 한 번 실행함 | `Missed::Skip`: 1분 넘게 늦었으면 실행하지 않음 |

운영자를 기다리는 실행도 끝난 실행이 아닙니다. 이런 실행이 다음 날 밤의 실행을 막지 않게 하려면 `Overlap::Start`를 고르고,
작업이 어제 이후에 새로 생긴 것만이 아니라 남아 있는 것을 모두 처리하도록 작성하세요.

두 가지 모두 스케줄에 지정합니다: `nightly().missed(Missed::Skip).overlap(Overlap::Start)`. 마찬가지로 `.tenant("red")`를 붙이면
실행이 테넌트 `red`에서 시작됩니다.

## 스케줄 목록 보기

```rust title="examples/retention/src/main.rs" items="show"
/// What a web page shows.
async fn show(client: &Client<PgStore>, out: &mut impl Write) -> Result {
    for schedule in client.schedules().await? {
        let last = schedule.last.as_deref().unwrap_or("nothing yet");
        let state = match (schedule.is_held, schedule.has_runner) {
            (true, _) => schedule.reason.as_deref().unwrap_or("held"),
            (_, false) => "nobody runs it",
            _ => "waits for its time",
        };
        writeln!(
            out,
            "{} ({} {}): {state}, last {last}",
            schedule.name, schedule.cron, schedule.zone
        )?;
    }
    Ok(())
}
```

러너가 없는 스케줄은 아무것도 시작하지 않습니다. 서비스가 내려가 있거나, 스케줄이 코드에서 빠진 경우입니다.

## 스케줄 보류하기와 삭제하기

`hold_schedule`은 사유를 기록하고 스케줄을 보류합니다. 보류된 스케줄은 풀릴 때까지 아무것도 시작하지 않습니다.
`release_schedule`은 보류를 풀고, 그 뒤의 다음 시각부터 다시 실행하게 합니다. 보류된 동안 놓친 시각은 메우지 않습니다. 이미 시작된
실행은 어느 쪽이든 계속 진행됩니다. 보류와 해제는 모든 테넌트에 대해 결정할 수 있는 사람만 할 수 있고, 자동화 도구는 할 수 없습니다.

```rust title="examples/retention/src/tests.rs" items="a_night_that_is_left_out"
#[tokio::test]
#[ignore = "needs PostgreSQL"]
async fn a_night_that_is_left_out() {
    let place = Place::new().await;
    let service = Service::new(&place.client);
    night(&place).await;
    let id = loop {
        if let Some(last) = place.schedule().await.last {
            break last;
        }
        sleep(Duration::from_millis(5)).await;
    };
    let done = place.client.wait(&retention(), &id).await.unwrap();
    assert!(matches!(done, Outcome::Ended(End::Completed(_))));

    let client = place.client.by(Caller::new("kim"));
    let why = "the auditors want to see the readings";
    client.hold_schedule("nightly", why).await.unwrap();
    night(&place).await;
    sleep(Duration::from_millis(300)).await;
    let mut shown = Vec::new();
    show(&client, &mut shown).await.unwrap();
    let shown = String::from_utf8(shown).unwrap();
    let expected = format!("nightly (10 0 * * * Asia/Seoul): {why}, last {id}\n");
    assert_eq!(shown, expected);

    client.release_schedule("nightly").await.unwrap();
    while place.schedule().await.next.is_none() {
        sleep(Duration::from_millis(5)).await;
    }
    let count = "SELECT count(*) FROM app_execution";
    assert_eq!(place.count(count).await, 1);
    service.ends().await;
    place.clean_up().await;
}
```

`delete_schedule`은 코드에서 빠진 스케줄을 삭제합니다. 실행 중인 프로세스가 아직 그 스케줄을 가지고 있으면 오류를 반환합니다.

## 스케줄 변경하기

코드에서 스케줄을 바꾸고 배포하면 됩니다. 두 버전의 프로세스가 함께 실행되는 동안에는 기존 시각이 적용됩니다. 마지막 구버전
프로세스가 끝나면 새 시각이 적용되며, 그 사이의 예정된 시각을 놓치지 않습니다. 이전 버전으로 롤백할 때도 똑같이 동작합니다.

정상적으로 종료하지 않고 죽은 프로세스는 30초 동안 더 실행 중인 것으로 간주합니다.
