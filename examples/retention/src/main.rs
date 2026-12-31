//! Every night, readings that are older than thirty days become one row for
//! each sensor and day. They are counted once, whenever the process dies.
//!
//! ```text
//! export DATABASE_URL=postgres://user:password@localhost/database
//! cargo run -p example-retention
//! ```

#[cfg(test)]
mod tests;

use ranvier::{
    Client, Cx, End, Failure, Flow, Flows, Outcome, PgStore, Retry, Round, Runner, Schedule, Tx,
    Workflow,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::error::Error;
use std::io::Write;
use std::time::Duration;
use tokio::sync::oneshot;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

const TABLES: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS reading (
        id int8 GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
        sensor text NOT NULL,
        taken_at timestamptz NOT NULL,
        value int8 NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS reading_daily (
        sensor text NOT NULL,
        day date NOT NULL,
        readings int8 NOT NULL,
        total int8 NOT NULL,
        PRIMARY KEY (sensor, day)
    )",
    "CREATE TABLE IF NOT EXISTS retention_log (
        night timestamptz PRIMARY KEY,
        readings int8 NOT NULL
    )",
];

/// How many readings one transaction takes.
const ROUND: i64 = 1000;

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

async fn create(pool: &PgPool) -> Result<Client<PgStore>> {
    for table in TABLES {
        sqlx::query(table).execute(pool).await?;
    }
    Ok(Client::new(PgStore::create(pool.clone(), "app").await?))
}

#[tokio::main]
async fn main() -> Result {
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    let client = create(&pool).await?;
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = tokio::spawn(runner(&client).run(async { _ = stopped.await }));

    // Nobody has to wait for the night to see it.
    let time: String = sqlx::query_scalar("SELECT date_trunc('milliseconds', now())::text")
        .fetch_one(&pool)
        .await?;
    let id = format!("by-hand-{}", time.replace(' ', "-"));
    client.start(&retention(), &id, &Night { time }).await?;
    let mut out = std::io::stdout();
    if let Outcome::Ended(End::Completed(readings)) = client.wait(&retention(), &id).await? {
        writeln!(out, "{readings} old readings were summed up")?;
    }
    show(&client, &mut out).await?;
    drop(stop);
    Ok(runner.await??)
}
