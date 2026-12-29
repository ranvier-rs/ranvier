---
translates: a0038a8789b63726c6aaf392ff0a597f8b0d8d77
title: 밤마다, 또는 십 분마다
description: 프로세스가 몇 개이든, 정해진 때에 워크플로를 한 번 시작합니다
sidebar:
  order: 5
---

일정은 정해진 때에 워크플로를 시작합니다. 예제는 밤마다 오래된 센서 기록을 요약합니다. 하루에 한 줄을 남기고 기록은 지웁니다.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
cargo run -p example-retention
```

`ranvier`의 feature `schedule`이 필요하고, 데이터베이스에서 하는 단계에는 `postgres`도 필요합니다.

## 언제인지 말하기

```rust title="examples/retention/src/main.rs" items="nightly runner"
/// Ten past midnight in Seoul.
fn nightly() -> Schedule {
    Schedule::cron("nightly", "10 0 * * *", "Asia/Seoul")
}

/// A real one runs in every process of the service until that ends. However
/// many there are, a night is done once.
fn runner(client: &Client<PgStore>) -> Runner<PgStore, ()> {
    let flows = Flows::new().with(retention());
    let flows = flows.schedule(nightly(), &retention(), |tick| Night { time: tick.local });
    Runner::new(client, (), flows)
}
```

- 때는 cron 표현입니다. 분, 시, 날, 달, 요일의 차례입니다. 날과 요일을 둘 다 주면 하나만 맞아도 됩니다.
- 때는 시간대의 시각입니다. Ranvier는 시스템의 시간대 정보를 씁니다. 작은 container처럼 그것이 없으면 build할 때 넣은 것을
  씁니다.
- 입력은 시계가 아니라 계획된 때에서 만듭니다. 자정에 프로세스가 내려가 있다가 여섯 시에 돌아와도, 어느 밤의 일인지 압니다.

서비스의 모든 프로세스가 같은 일정을 가지고, 한 때는 실행 하나입니다. id는 `~nightly@2027-01-30T15:10:00Z`처럼 이름과 때로
만들므로 다른 실행처럼 찾을 수 있습니다.

일정의 이름을 바꾸지 마세요. 이름이 다르면 다른 일정입니다. 바꾸었다면 옛것을 [지우세요](#일정-세우기).

## 할 일

```rust title="examples/retention/src/main.rs" items="Night sum_up"
#[derive(Clone, Serialize, Deserialize)]
struct Night {
    /// The time of the plan, such as `2027-01-31T00:10:00+09:00`.
    time: String,
}

/// One round: some old readings go, and the rows of their days grow. `before`
/// is how many went in the rounds before this one.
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

`repeat_tx` 단계입니다. `Round::Done`이라고 할 때까지 짧은 트랜잭션을 하나씩 되풀이합니다. `Round::More`로 준 것은 같은
트랜잭션에 적히고 다음 차례가 받습니다. 프로세스가 죽으면 다른 것이 다음 차례부터 이어 가고, 어떤 기록도 두 번 세지 않습니다.

```rust title="examples/retention/src/main.rs" items="note retention"
/// For whoever asks whether it was done.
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

`step_tx`는 트랜잭션 하나입니다. 데이터베이스의 오류에는 `Failure::database`를 씁니다. 트랜잭션이 취소되었으므로 다시 해도 되는
단계가 됩니다.

## 시계가 바뀔 때

시와 분이 정해진 일정은 하루에 한 번입니다. 서머타임으로 시계가 바뀌는 이틀도 그렇습니다. 없는 시각이면 건너뛴 틈 바로 뒤에,
두 번 있는 시각이면 처음에 합니다. `*/10 * * * *`처럼 계속 도는 일정은 실제로 흐르는 시간을 따릅니다.

## 너무 오래 걸리거나 아무도 없을 때

| | 기본 | 다른 선택 |
|---|---|---|
| 앞의 실행이 끝나지 않았다 | `Overlap::Skip`: 시작하지 않고 `skipped`로 센다 | `Overlap::Start`: 옆에 하나 더 시작한다 |
| 도는 프로세스가 없었거나, 저장소가 새 일을 받지 않았다 | `Missed::Last`: 놓친 때 가운데 마지막 것을 한 번 한다 | `Missed::Skip`: 1분 넘게 지났으면 하지 않는다 |

사람을 기다리는 실행은 끝난 것이 아닙니다. 그것이 다음 밤을 막지 않게 하려면 `Overlap::Start`를 고르고, 어제부터 새로 생긴 것이
아니라 지금 있는 것을 처리하게 하세요.

둘 다 일정과 함께 말합니다: `nightly().missed(Missed::Skip).overlap(Overlap::Start)`. 마찬가지로 `.tenant("red")`는 그 tenant에서
시작합니다.

## 보기

```rust title="examples/retention/src/main.rs" items="show"
/// What a screen shows.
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

runner가 없는 일정은 아무것도 시작하지 않습니다. 서비스가 내려가 있거나, 일정이 코드에서 없어진 것입니다.

## 일정 세우기

`hold_schedule`은 까닭을 받아 일정을 세웁니다. `release_schedule`은 다음 때부터 다시 가게 하고, 그동안의 것을 메우지 않습니다.
이미 시작한 것은 어느 쪽이든 이어 갑니다. 모든 tenant에 대해 정할 수 있는 사람만 할 수 있고, 자동화된 도구는 할 수 없습니다.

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

`delete_schedule`은 코드에 없는 일정을 지웁니다. 어느 프로세스가 가지고 있는 동안은 오류입니다.

## 일정 바꾸기

코드에서 바꾸고 배포하면 됩니다. 두 버전의 프로세스가 함께 도는 동안은 옛 때가 유효합니다. 마지막 옛 프로세스가 끝나면 새 때가
유효하고, 그 사이의 때를 잃지 않습니다. 옛 버전으로 돌아가는 것도 다르지 않습니다.

말없이 죽은 프로세스는 30초 동안 더 도는 것으로 봅니다.
