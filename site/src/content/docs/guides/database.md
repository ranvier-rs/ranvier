---
title: Executions in your database
description: Keep the journal in PostgreSQL, start executions in your own transactions and show them
sidebar:
  order: 2
---

With `PgStore` the journal is in your PostgreSQL (15 or newer), in tables next to your own. Executions outlive
the process, and any process that has a runner goes on with them.

The example sends an alert to a webhook, and writes it into a file if the webhook does not take it.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
export WEBHOOK=http://localhost:8080/alerts
cargo run -p example-alert-delivery -- disk "The disk is full"
```

It needs the feature `postgres` of `ranvier`.

## The tables

`PgStore::create(pool, "alert")` creates the tables if there are none, and `PgStore::open` only looks for them:
use that if your service may not create any. The second argument is the beginning of their names, here
`alert_execution` and so on. It can contain a schema, as in `ops.alert`.

## Starting in your transaction

An execution often belongs to a row of yours: no order without its execution, and no execution without its
order. `start_in` starts it in your transaction. If that is rolled back, the execution was never there.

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

`wake` tells the runners at once. Without it, one of them finds the execution within five seconds.

## Saying what happened

The webhook is outside of the database, so the step has to say what became of the alert. This is how that looks
for HTTP:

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

- No connection: the alert was not sent, so it can be sent again.
- No answer: it may have arrived. A person decides, and nobody gets the alert twice.
- 429 or 503 with `Retry-After`: `Failure::later` waits as long as the server asks for.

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

`or_else` is done instead if the step is refused, and only then: not if nobody knows whether it happened.

## Running

A runner in every process of the service is enough. If one of them dies, another one takes its executions over
after 30 seconds.

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// A real one runs in every process of the service until that ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook does not hold up the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

`run` takes a future that says when to stop. The steps that are under way are then finished, and the executions
are given back, so that another process goes on with them at once.

## Showing them

There is a row for every execution, which you can read and join with your own tables:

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

Only read it. Whatever changes an execution goes through `Client`: see
[When an execution stops](/guides/stopped/).

## Deleting

Executions stay until you delete them. Do that from time to time, for each workflow:

```rust title="examples/payroll/src/main.rs" items="clean_up"
/// Deletes what ended long ago, as it is done once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

The ones that their steps have waited for go with them. An execution stays if it has not ended, or if an answer came
after a person had decided without it: look at that one first. A deleted id can be started again, and that is a new
execution then. So keep them for longer than somebody may repeat a start.

## Steps in the database

If the effect of a step is SQL, use `step_tx` instead of `step`. The function gets a transaction, and Ranvier
commits it together with the journal: the effect is there exactly once, whenever the process dies. Do not send `COMMIT` or `ROLLBACK` in it. `undo_tx` is
the same for an undo, and `repeat_tx` divides a long job into many short transactions. The
[nightly job](/guides/schedules/) has both.
