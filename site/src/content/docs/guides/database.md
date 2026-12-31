---
title: Storing executions in PostgreSQL
description: Keep the journal in PostgreSQL, start executions inside your own transactions, and query them directly
---

With `PgStore` the journal lives in your PostgreSQL database (version 15 or newer), in tables next to your own.
Executions outlive the process, and any process that runs a `Runner` can continue them.

The example sends an alert to a webhook, and writes the alert to a file if the webhook does not accept it.

```sh
export DATABASE_URL=postgres://user:password@localhost/database
export WEBHOOK=http://localhost:8080/alerts
cargo run -p example-alert-delivery -- disk "The disk is full"
```

This needs the `postgres` feature of the `ranvier` crate.

## Creating the tables

`PgStore::create(pool, "alert")` creates the tables if they do not exist yet, and `PgStore::open` only checks that they
exist: use `open` if your service is not allowed to create tables. The second argument is the table name prefix, which
gives names such as `alert_execution`. It can include a schema, as in `ops.alert`.

## Starting in your own transaction

An execution often belongs to one of your rows: there should be no order without its execution, and no execution
without its order. `start_in` starts the execution inside your transaction. If the transaction is rolled back, the
execution never existed.

```rust title="examples/alert-delivery/src/main.rs" items="raise"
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
```

`wake` notifies the runners at once. Without it, a runner still finds the execution within five seconds.

## Reporting the outcome of a step

The webhook is outside the database, so the step has to report what happened to the alert. This is how that looks for
HTTP:

```rust title="examples/alert-delivery/src/main.rs" items="send"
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
```

- No connection (`Failure::temporary`): the alert was not sent, so it can safely be sent again.
- No response (`Failure::unknown`): the alert may have arrived. An operator decides, so nobody receives it twice.
- 429 or 503 with `Retry-After`: `Failure::later` waits as long as the server asks.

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

`or_else` runs instead only when the step is refused, not when nobody knows whether the side effect happened.

## Running the workers

One runner in each process of the service is enough. If a process crashes, another runner takes over its executions
after 30 seconds.

```rust title="examples/alert-delivery/src/main.rs" items="runner"
/// In production, a runner runs in every process of the service until the process ends.
fn runner(client: &Client<PgStore>, app: App) -> Runner<PgStore, App> {
    let flows = Flows::new().with(alert_delivery()).on_trouble(operators());
    // One slow webhook must not block the others.
    Runner::new(client, app, flows).concurrency(8)
}
```

`run` takes a future that resolves when the runner should stop. The runner then finishes the steps that are under way
and hands its executions back, so another process can continue them at once.

## Querying executions

Every execution has a row that you can read and join with your own tables:

```rust title="examples/alert-delivery/src/main.rs" items="latest"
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
```

Treat these rows as read-only. Every change to an execution goes through `Client`: see
[Handling stopped executions](/guides/stopped/).

## Deleting old executions

Executions stay until you delete them. Delete old ones regularly, for each workflow:

```rust title="examples/payroll/src/main.rs" items="clean_up"
/// Deletes executions that ended long ago. Call it once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

The child executions that their steps waited for are deleted with them. An execution stays if it has not finished, or
if a step's result arrived after the step had already been settled without it: look at that one first. A deleted ID
can be started again, and that starts a new execution. So keep executions longer than a caller might repeat a start.

## Database steps

If the side effect of a step is SQL, use `step_tx` instead of `step`. The function receives a transaction, and Ranvier
commits it together with the journal: the change happens exactly once, even if the process crashes. Do not send
`COMMIT` or `ROLLBACK` in it; a step that does is held for an operator. `undo_tx` does the same for an undo, and
`repeat_tx` splits a long job into many short transactions. The [nightly job](/guides/schedules/) uses `repeat_tx`.
