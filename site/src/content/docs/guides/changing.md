---
title: Changing workflows safely
description: Deploy a new workflow version while executions are waiting, roll back, change limits without a deployment, and stop a store from accepting new work
---

An execution can take weeks, and your program changes in the meantime. This guide explains which changes need no
extra work, and what to write for the others.

The example is a trip. It was booked yesterday with version 1 of the workflow, and is paid after version 2 has been
deployed:

```sh
cargo run -p example-upgrade
```

```text
book a room in Lisbon
send a fax about the room 7
Ended(Completed("a ticket for the room 7 without insurance"))
```

## What happens in a deployment

A runner continues only executions whose workflow definition it has. While old processes are running, they continue
the executions that started under the old definition, and the new processes handle the new ones. Once no process has
the old definition any more, the new processes take over the remaining executions.

They take over an execution only if its history fits the new definition: every finished step must still exist under
the same name, and must still have an undo if it had one, or still have none if it had none. Steps that have not
started yet can change in any way.

| Change | What it needs |
|---|---|
| New code in a step, new retries or timeouts | Nothing |
| Steps added, removed, or changed after the point the execution has reached | Nothing |
| A step added, removed, or renamed before that point | A new version |
| A new type for the input or a result, or a new meaning for a value | A new version |
| A stream after the point the execution has reached | Not possible: there is no reader to receive the items. Cancel the execution, or keep the old process running until the execution has ended |

Changing a type without changing the version is a mistake that the definition does not reveal. If the old value
cannot be deserialized, the execution waits. If it can be deserialized but means something else, nobody notices.

## Releasing a new version

Give the workflow a `version`, and add an `Upgrade` that says how executions of the previous version continue. A
workflow without a `version` has version 1.

```rust title="examples/upgrade/src/main.rs" items="trip from_version_1"
/// Version 2 changes the type of a booking, renames the step that makes it,
/// adds one step, and removes another.
fn trip(attempts: u32) -> Workflow<Office, String, String> {
    Flow::new("trip")
        .version("2")
        .step("reserve", reserve)
        .retry(Retry::attempts(attempts))
        .undo(cancel)
        .step("insure", insure)
        .undo(end_insurance)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .upgrade(from_version_1())
        .build()
}

fn from_version_1() -> Upgrade {
    let insured = false;
    Upgrade::from("1")
        .renamed("book", "reserve")
        .value("book", move |number: u32| Ok(Booking { number, insured }))
        .removed("fax")
        // Trips that were already past this step were never insured.
        .inserted("insure", |booking: Booking| Ok(booking))
}
```

For comparison, this was version 1:

```rust title="examples/upgrade/src/old.rs" items="trip"
pub(crate) fn trip() -> Workflow<Office, String, String> {
    Flow::new("trip")
        .step("book", book)
        .undo(cancel)
        .step("fax", fax)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .build()
}
```

- `renamed` and `removed` take the old name of the step, and `inserted` takes the new name. A step inside a lane is
  named by its path: `prepare/payment/charge`. For the lanes of a list, write `*` instead of the index: `lines/*/pack`.
- `value` converts the result of a finished step, `input` converts the input, and `position` converts the saved
  position of a `repeat_tx` or a stream. The undos receive the converted values as well.
- `inserted` is for executions that are already past the new step. For them the step counts as finished with the given
  value; it never ran and will not be undone. Executions that have not reached it yet run it normally.
- A step with an undo cannot be removed from an execution that has started it, because nothing could undo it any more.
  The same applies to a `repeat_tx` or a stream that has saved a position, and to a step that waits for another
  execution. Any other step can be removed, even if nobody knows whether it ran.

The upgrade functions must depend only on the value they receive. What they return is written to the journal once,
when the execution is taken over; earlier records stay as they are.

For version 3, keep the upgrade from version 1 and add one from version 2. An execution of version 1 goes through both.
When no execution of a version is left, delete its upgrade; the check below tells you whether any are left.

If a process of the old version was presumed dead and its executions were taken over, a result it reports later is
only recorded, not used. That step waits for an operator.

## Checking before a deployment

Only the new build has the new types, so the check must run with the new build. Add the commands of
`ranvier::tooling` to your binary:

```rust title="examples/upgrade/src/main.rs" items="main"
#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    // Handles `plans`, `check`, and `prefer`. All other arguments are for the program itself.
    let args = std::env::args().skip(1);
    if let Some(code) = tooling::run(args, &flows(), open).await {
        return Ok(code);
    }
    today().await?;
    Ok(ExitCode::SUCCESS)
}
```

| Command | Description |
|---|---|
| `check` | Lists the executions that could not continue with this build, with the step and the reason. Exits with status 1 if there is at least one. It deserializes their values with the new types, but writes nothing and runs no step |
| `check --skip NAME` | Skips a workflow, for example one that another service runs |
| `plans` | Prints the definitions as JSON, so you can [compare them](/guides/terminal/#comparing-workflow-definitions) in a code review. It does not open the store |
| `prefer NAME` | For rolling back; see below |

Run `check` with the new build against the production database before the first new process starts.

An execution that does not fit is not lost. Its row records the reason, nothing is written to its journal, and it
continues once a process with a matching definition is running.

## Rolling back

When you deploy the previous build again, it does not take over executions that started with the newer one, because
the shape of a definition does not show whether the older code understands their values. These executions wait until
the newer build, or an even newer one, is running again.

If you know that the older code can continue them, mark its definition with `prefer NAME` or
`client.prefer(&workflow)`. From then on, that definition counts as the latest one. If you later deploy the newer build
again, run `prefer` for it as well.

## Changing a running runner

`runner.handle()` lets you change a runner while it is running, without a deployment:

```rust title="examples/upgrade/src/main.rs" items="be_patient"
/// The hotels are slow today. An admin page for operators would call this. Every
/// process has its own runner, so call it in each of them.
async fn be_patient(handle: &Handle<MemoryStore, Office>) -> Result<(), ReplaceError> {
    handle.replace(&trip(50)).await
}
```

- If the steps are the same, the new retries and timeouts apply to every attempt that starts from now on. A retry that
  is already scheduled keeps its time.
- If the steps differ, the rules of a deployment apply. If any execution could not continue, nothing changes, and the
  error lists the executions that do not fit.
- `handle.concurrency(n)` changes how many executions run at the same time.

The change applies only to this process, and only until it exits. But executions that have continued with the new
steps do not switch back by themselves: when the process restarts with its original build, those executions wait as
described in "Rolling back". Deploy the new definition before that, or run `prefer` for the old one.

## Stopping new work

A store has a mode. Every process sees it, including processes that only start executions and processes of an older
build.

```rust title="examples/upgrade/src/tests.rs" items="a_store_that_takes_nothing_new"
#[tokio::test(start_paused = true)]
async fn a_store_that_takes_nothing_new() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    runs(&client, &office).await;
    let rome = "Rome".to_owned();
    client.start(&trip(3), "t-1", &rome).await.unwrap();

    let why = "moving to another database";
    client.set_mode(Mode::Draining, why).await.unwrap();
    let refused = client.start(&trip(3), "t-2", &rome).await;
    assert_eq!(refused, Err(StartError::NotAccepting));

    // The trip that is already there runs to its end.
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}
```

| Mode | New executions | Existing executions |
|---|---|---|
| `Open` | Accepted | Continue |
| `Draining` | Refused with `StartError::NotAccepting` | Continue to the end, together with the executions their steps start |
| `Stopped` | Refused with `StartError::NotAccepting` | No step and no undo starts. Results of running attempts, signals, and requests are still recorded |

When `set_mode` returns, every execution accepted before it is in the tables, and no other one can start. So a
draining store is empty when this query returns 0:

```sql
SELECT count(*) FROM app_execution WHERE ended_at IS NULL;
```

Two things to know:

- Executions that a step starts with `client.start` are still accepted; otherwise existing executions could not end. A
  task that the step has spawned does not count as the step, so its starts are refused.
- A workflow that starts itself again keeps the store from ever becoming empty. Cancel it.

`set_mode` waits for open transactions in which `start_in` has started an execution. If such a transaction stays open
too long, `set_mode` returns `ActError::Busy`, and the mode does not change.

## After restoring a backup

The journal of a restored database ends at the time of the backup. Anything that happened later is missing from it,
and a runner would immediately do it again, for example charge a card twice. So stop the store before you start any
process:

```sql
UPDATE app_format
SET mode = 'stopped', mode_reason = 'restored', mode_at = now(), mode_by = NULL;
```

The [schedules](/guides/schedules/) were restored to the time of the backup as well. Every scheduled time since the
backup would start as soon as the store opens, even if it already ran. Hold all schedules:

```sql
UPDATE app_schedule SET held = true, held_reason = 'restored', held_by = NULL;
```

Then start your program. It runs nothing while the store is stopped. These are the executions that may have made
progress after the backup:

```sql
SELECT id, workflow, state, step, updated_at FROM app_execution
WHERE ended_at IS NULL ORDER BY updated_at DESC;
```

Compare them with the records of the other systems, such as the payment provider and the carrier. The steps use the
same idempotency keys as before, so a system that accepts these keys does nothing twice. These executions can
continue.

Executions that started after the backup are missing entirely. Nothing continues them, and nothing undoes them: look
for payments that belong to no execution, and refund them manually. This is easy if your steps send the execution ID to
the other system. If someone submits the same request again, it starts from scratch, with new keys.

Signals that arrived after the backup are lost as well. You can send them again while the store is stopped.

If a step ran but the journal does not know about it, and running it again would be wrong, cancel the execution with
`client.cancel(id)`. This undoes the steps recorded in the journal; undo that one step manually.

Then open the store with `client.set_mode(Mode::Open, "compared with the bank")`, and release the schedules one by
one with `client.release_schedule(name)`. Each one continues with its next scheduled time. Start manually any missed
run that has not been done yet.
