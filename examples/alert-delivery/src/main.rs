//! An alert that is sent to a webhook, or written into a file if the webhook
//! does not take it. If nobody knows whether it arrived, it is not sent again:
//! a person looks, and the file says so.
//!
//! ```text
//! export DATABASE_URL=postgres://user:password@localhost/database
//! export WEBHOOK=http://localhost:8080/alerts
//! cargo run -p example-alert-delivery -- disk "The disk is full"
//! ```

#[cfg(test)]
mod tests;

use ranvier::{Client, Cx, Failure, Flow, Flows, PgStore, Retry, Runner, Trouble, Workflow};
use reqwest::header::RETRY_AFTER;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::error::Error;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::oneshot;

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

/// What the steps need. The address can be a secret: here it does not get into
/// the journal.
struct App {
    http: reqwest::Client,
    webhook: String,
    file: PathBuf,
}

#[derive(Clone, Serialize, Deserialize)]
struct Alert {
    rule: String,
    text: String,
}

/// Another address after a redirect would get a `GET` without the alert, and its
/// answer would look as if the alert had arrived.
fn http() -> reqwest::Client {
    let client = reqwest::Client::builder().redirect(Policy::none());
    client.build().expect("it needs nothing of the system")
}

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

async fn write(cx: Cx<App>, alert: Alert) -> std::result::Result<String, Failure> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&cx.file);
    file.and_then(|mut file| writeln!(file, "{}: {}", alert.rule, alert.text))
        .map_err(|error| Failure::refused(error.to_string()))?;
    Ok(cx.file.display().to_string())
}

fn alert_delivery() -> Workflow<App, Alert, String> {
    Flow::new("alert-delivery")
        .step("send", send)
        .retry(Retry::attempts(3).doubling(Duration::from_secs(1), Duration::from_secs(60)))
        .timeout(Duration::from_secs(30))
        .or_else("write", write)
        .build()
}

/// Somebody has to be notified in another way than by the webhook that does not
/// work. Here that is a file.
async fn report(cx: Cx<App>, trouble: Trouble) -> std::result::Result<String, Failure> {
    let Trouble {
        execution, state, ..
    } = trouble;
    let reason = trouble.reason.unwrap_or_default();
    let alert = Alert {
        rule: "somebody has to look".into(),
        text: format!("{execution} is {state}: {reason}"),
    };
    write(cx, alert).await
}

/// Started for every execution that fails or waits for an operator.
fn operators() -> Workflow<App, Trouble, String> {
    Flow::new("operators").step("report", report).build()
}

const COOLDOWN: &str = "CREATE TABLE IF NOT EXISTS alert_cooldown (
    rule text PRIMARY KEY,
    raised_at timestamptz NOT NULL
)";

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

/// In production, a runner runs in every process of the service until the process ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook must not block the others.
    Runner::new(client, app, flows).concurrency(8)
}

#[tokio::main]
async fn main() -> Result {
    let mut words = std::env::args().skip(1);
    let alert = Alert {
        rule: words.next().ok_or("which rule?")?,
        text: words.next().ok_or("what happened?")?,
    };
    let app = App {
        http: http(),
        webhook: std::env::var("WEBHOOK")?,
        file: "alerts.log".into(),
    };
    let pool = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    sqlx::query(COOLDOWN).execute(&pool).await?;
    let client = Client::new(PgStore::create(pool.clone(), "alert").await?);

    let (stop, stopped) = oneshot::channel::<()>();
    let runner = tokio::spawn(runner(&client, app).run(async { _ = stopped.await }));
    if let Some(id) = raise(&pool, &client, &alert).await? {
        client.wait(&alert_delivery(), &id).await?;
    }
    let mut out = std::io::stdout();
    for (id, state, reason) in latest(&pool).await? {
        writeln!(out, "{state:10} {id} {}", reason.unwrap_or_default())?;
    }
    drop(stop);
    Ok(runner.await??)
}
