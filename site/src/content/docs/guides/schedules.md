---
title: Every night, or every ten minutes
description: Start a workflow at certain times, once, however many processes there are
sidebar:
  order: 5
---

A schedule starts a workflow at certain times. The example sums up old sensor readings every night: one row a day is
kept, and the readings go.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
cargo run -p example-retention
```

It needs the feature `schedule` of `ranvier`, and `postgres` for the steps in the database.

## Saying when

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

- The times are a cron expression: minute, hour, day of the month, month, day of the week. If both days are given,
  one of them is enough.
- They are those of a time zone. Ranvier takes the time zones of the system. If there are
  none, as in a small container, it takes those it was built with.
- The input is made from the time of the plan, not from the clock. If the process was down at midnight and is back at
  six, the job still knows which night it is for.

Every process of the service has the same schedule, and each time is one execution. Its id is made of the name and the
time, such as `~nightly@2027-01-30T15:10:00Z`, so you find it like any other one.

Do not rename a schedule: under another name it is another one. [Delete](#holding-one) the old one then.

## The job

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

This is a `repeat_tx` step: it does one short transaction after the other, until it says `Round::Done`. What it gives
with `Round::More` is written in the same transaction, and the next round gets it. If the process dies, another one
goes on with the next round, and no reading is counted twice.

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

`step_tx` is a single transaction. For an error of the database there is `Failure::database`: the transaction is rolled
back, so the step can be done again.

## When the clocks change

A schedule with fixed hours and minutes comes once a day, also on the two days when the clocks change. If its time
does not exist, it comes right after the gap. If it exists twice, it comes the first time. A schedule that runs all the
time, such as `*/10 * * * *`, follows the time that really passes.

## When it takes too long, or nobody is there

| | Default | Instead |
|---|---|---|
| The execution before has not ended | `Overlap::Skip`: nothing starts, and `skipped` counts it | `Overlap::Start`: another one starts beside it |
| No process ran, or the store took nothing new | `Missed::Last`: the last of the missed times is made up for, once | `Missed::Skip`: nothing is, if it was more than a minute ago |

An execution that waits for a person has not ended. If it should not hold up the next night, choose `Overlap::Start`,
and let the job do what is there, not what is new since yesterday.

Both are said with the schedule: `nightly().missed(Missed::Skip).overlap(Overlap::Start)`. In the same way,
`.tenant("red")` starts it in a tenant.

## Seeing them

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

A schedule that has no runner starts nothing: the service is down, or the schedule is not in its code any more.

## Holding one

`hold_schedule` stops one, with a reason. `release_schedule` lets it go on with its next time, and nothing is made up
for. What has started goes on either way. Only somebody who may decide for all tenants can do that, and no automated
tool.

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

`delete_schedule` deletes one that is not in the code any more. As long as a process has it, that is an error.

## Changing one

Change it in the code and deploy. While processes of both versions run, the old times hold. When the last old process
has ended, the new times do, and no time between the two is lost. Going back to the old version is no different.

A process that died without a word counts as running for 30 seconds more.
