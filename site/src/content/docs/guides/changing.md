---
title: Changing what runs
description: Deploy a new version while executions wait, go back, change limits at once, and close a store for new work
sidebar:
  order: 6
---

An execution can take weeks, and your program changes meanwhile. This guide says which changes need nothing, and what
to write for the others.

The example is a trip. It was booked yesterday with version 1 of the program, and is paid when version 2 runs:

```sh
cargo run -p example-upgrade
```

```text
book a room in Lisbon
send a fax about the room 7
Ended(Completed("a ticket for the room 7 without insurance"))
```

## What happens in a deployment

A runner goes on only with a definition it has. While old processes run, they go on with what began there, and the
new ones with what is new. Once no process has the old definition any more, the new one takes the rest over.

It does so if what has happened fits: every step that is done is still there with the same name, and still has or
still lacks an undo. What has not begun may be anything.

| Change | What it needs |
|---|---|
| Other code in a step, other retries and time limits | nothing |
| Steps added, removed or changed after the place where the execution is | nothing |
| A step added, removed or renamed before it | a new version |
| Another type for the input or a result, or another meaning | a new version |
| A stream after the place where the execution is | it cannot: nobody is there to take the items. Cancel it, or keep the old process until it has ended |

A new type with an old version is a mistake that the definition does not show. If the old value cannot be read, the
execution waits. If it can be read and means something else, nobody notices.

## A new version

Give the workflow a `version`, and say how executions of the version before go on. One that says nothing has version 1.

```rust title="examples/upgrade/src/main.rs" items="trip from_version_1"
/// Version 2 has another type for a booking, another name for the step that
/// makes it, one step more, and one less.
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
        // Trips that are past this step were never insured.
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

- `renamed` and `removed` take the name the step had, `inserted` the one it has now. In a lane it is an address:
  `prepare/payment/charge`. For the lanes of a list, write `*` for the number: `lines/*/pack`.
- `value` changes the result of a step that is done, `input` the input, and `position` how far a `repeat_tx` or a
  stream has come. The undos get the new values as well.
- `inserted` is for executions that are past the step. For them it was never done, and will not be undone. The others do
  it.
- A step with an undo cannot be removed from an execution that has begun it: nobody could undo it. The same holds for a
  repeated transaction or a stream that has written how far it has come, and for a step that waits for another
  execution. Any other step can go, also if nobody knows whether it happened.

The functions must follow from the value and nothing else. What they give is written to the journal once, when the
execution is taken over; the records before stay as they are.

With version 3, keep the upgrade from version 1 and add one from version 2. An execution of version 1 takes both. When no
execution of a version is left, delete its upgrade; the check below says whether that is so.

An answer that comes back from a process of the old version, after it was taken for dead, is only noted. Its step
waits for a person.

## Checking before a deployment

Only the new build has the new types, so the new build has to answer. Give your binary the commands of
`ranvier::tooling`:

```rust title="examples/upgrade/src/main.rs" items="main"
#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    // `plans`, `check` and `prefer`. Everything else is for the program itself.
    let args = std::env::args().skip(1);
    if let Some(code) = tooling::run(args, &flows(), open).await {
        return Ok(code);
    }
    today().await?;
    Ok(ExitCode::SUCCESS)
}
```

| Command | |
|---|---|
| `check` | Lists the executions that could not go on with this build, with the step and the reason. It ends with 1 if there is one. It reads their values with the new types, writes nothing and does no step |
| `check --skip NAME` | Leaves a workflow out, for example one that another service runs |
| `plans` | Writes the definitions as JSON, to [compare them](/guides/terminal/#what-has-changed-in-a-definition) in a review. It does not open the store |
| `prefer NAME` | For going back, see below |

Run `check` with the new build against the database in production, before the first new process starts.

An execution that does not fit is not lost. Its row says why, nothing is written to its journal, and it goes on when a
process that fits is there.

## Going back

When you deploy the build before, it does not take over what began with the newer one. The shape of a definition does
not show whether the older code understands the values. These executions wait until the newer build is back, or a still
newer one.

If you know that the older code can go on with them, say so with `prefer NAME`, or
`client.prefer(&workflow)`. From then on its definition is the latest one. To deploy the newer build once more after
that, prefer it as well.

## Without a deployment

`runner.handle()` changes a runner while it runs:

```rust title="examples/upgrade/src/main.rs" items="be_patient"
/// The hotels are slow today. For a page of the operators: every process has a
/// runner of its own, so it is called in each of them.
async fn be_patient(handle: &Handle<MemoryStore, Office>) -> Result<(), ReplaceError> {
    handle.replace(&trip(50)).await
}
```

- With the same steps, the new retries and time limits hold for every attempt that begins from now on. The time of the
  next attempt does not change if it is planned already.
- With other steps, the rules of a deployment hold. If an execution could not go on, nothing changes, and the error lists
  what does not fit.
- `handle.concurrency(n)` changes how many executions run at the same time.

It changes this process only, until it ends. But what has gone on with other steps does not go back by itself: when the
process starts again with its own build, those executions wait as described in "Going back". Deploy the new definition
before that, or prefer the old one.

## Taking nothing new

A store has a mode. All processes see it, also those that only start executions, and those of an older build.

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

    // The trip that is there goes on to its end.
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}
```

| Mode | Starts | What is there |
|---|---|---|
| `Open` | yes | goes on |
| `Draining` | `StartError::NotAccepting` | goes on to its end, with the executions its steps start |
| `Stopped` | `StartError::NotAccepting` | no step and no undo begins. Answers, signals and requests are written |

When `set_mode` returns, every start that was let in before is in the tables, and no other one follows. So a store that
is draining is empty when this gives 0:

```sql
SELECT count(*) FROM app_execution WHERE ended_at IS NULL;
```

Two things to know:

- What a step starts with `client.start` is let in, or executions that are there could not end. A task that the step has
  spawned does not count as the step.
- A workflow that starts itself again keeps the store from being empty. Cancel it.

`start_in` waits for the end of your transaction. If one stays open too long, `set_mode` gives `ActError::Busy`, and
nothing has changed.

## After a backup was restored

The journal of a restored database ends with the backup. What happened later is not in it, and a runner would do it
again at once: charge a card twice, for example. So before you start any process, stop the store:

```sql
UPDATE app_format
SET mode = 'stopped', mode_reason = 'restored', mode_at = now(), mode_by = NULL;
```

The [schedules](/guides/schedules/) went back as well. Whatever should have come since the backup would start as soon
as the store is open, also if it was done already. Hold them all:

```sql
UPDATE app_schedule SET held = true, held_reason = 'restored', held_by = NULL;
```

Then start your program. It runs nothing. These are the executions that may have gone on after the backup:

```sql
SELECT id, workflow, state, step, updated_at FROM app_execution
WHERE ended_at IS NULL ORDER BY updated_at DESC;
```

Compare them with what the other systems say: the payment provider, the carrier. The idempotency keys are the same as
before, so a system that takes them does nothing twice. These executions can go on.

What was started after the backup is not there at all. Nobody goes on with it, and nobody undoes it: look for payments that
belong to no execution, and pay them back by hand. This is easy if your steps tell the other system the id of the
execution. If somebody asks for the same once more, it begins anew, with other keys.

Signals that came after the backup are gone as well. While the store is stopped you can give them once more.

If a step has happened that the journal does not know, and to do it again would be wrong, cancel the execution with
`client.cancel(id)`. It undoes what is in the journal; undo that one step by hand.

Then open the store with `client.set_mode(Mode::Open, "compared with the bank")`, and let the schedules go one by
one with `client.release_schedule(name)`. They go on with their next time. What was missed and is not done yet, you
start by hand.
