---
title: Running workflows on a schedule
description: Start a workflow at set times, exactly once per time, no matter how many processes are running
---

A schedule starts a workflow at set times. The example summarizes old sensor readings every night: it keeps one
summary row per day and deletes the readings.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
cargo run -p example-retention
```

It needs the `schedule` feature of `ranvier`, and the `postgres` feature for the steps that run in the database.

## Defining a schedule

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

- The times are a cron expression: minute, hour, day of the month, month, day of the week. If you set both the day of
  the month and the day of the week, the schedule runs when either one matches.
- The times are local times in the given time zone. Ranvier uses the system's time zone data. If the system has none,
  as in a minimal container, Ranvier uses the data built into it.
- The input is built from the scheduled time, not from the current clock. If the process was down at midnight and comes
  back at 6:00, the job still knows which night it is for.

Every process of the service registers the same schedule, and each scheduled time starts exactly one execution. Its
ID is made of the schedule name and the time, such as `~nightly@2027-01-30T15:10:00Z`, so you can look it up like any
other execution.

Do not rename a schedule: a schedule with a new name is a different schedule. If you do rename one,
[delete](#holding-and-deleting-schedules) the old one.

## The scheduled workflow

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

This is a `repeat_tx` step: it runs one short transaction after another until it returns `Round::Done`. The value
it returns in `Round::More` is saved in the same transaction and passed to the next round. If the process dies, another
runner continues with the next round, and no reading is counted twice.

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

`step_tx` runs the step in a single transaction. For database errors, use `Failure::database`: the transaction is
rolled back, so the step can safely be retried.

## Daylight saving time

A schedule with a fixed hour and minute runs once a day, even on the two days when daylight saving time (DST) starts
or ends. If its time is skipped, it runs right after the gap. If its time occurs twice, it runs the first time. A
schedule that runs at intervals, such as `*/10 * * * *`, follows the time that actually passes.

## Overlapping and missed runs

| Situation | Default | Alternative |
|---|---|---|
| The previous execution has not ended | `Overlap::Skip`: nothing starts, and `skipped` counts the skipped run | `Overlap::Start`: a new execution starts alongside the previous one |
| No process was running, or the store was not accepting new executions | `Missed::Last`: the most recent missed time is run once, late | `Missed::Skip`: a missed time is skipped if it is more than a minute late |

An execution that waits for an operator has not ended. If it should not block the next night's run, choose
`Overlap::Start`, and write the job to process everything that is pending, not only what is new since yesterday.

Set both on the schedule: `nightly().missed(Missed::Skip).overlap(Overlap::Start)`. In the same way,
`.tenant("red")` starts its executions in the tenant `red`.

## Listing schedules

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

A schedule that has no runner starts nothing. Either the service is down, or the schedule is no longer in its code.

## Holding and deleting schedules

`hold_schedule` holds a schedule and records a reason: it starts nothing until it is released. `release_schedule`
lets it continue with its next time after the release, and missed times are not made up for. Executions that have
already started continue either way. Only a person who may act for all tenants can hold or release a schedule, not an
automated tool.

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

`delete_schedule` deletes a schedule that is no longer in the code. While a running process still has it,
`delete_schedule` returns an error.

## Changing a schedule

Change the schedule in the code and deploy. While processes of both versions are running, the old times apply. When
the last old process has ended, the new times apply, and no scheduled time in between is lost. Rolling back to the old
version works the same way.

A process that crashed without shutting down cleanly still counts as running for another 30 seconds.
