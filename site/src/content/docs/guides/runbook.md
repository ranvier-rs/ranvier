---
title: Operations runbook
description: What to check and what to do, step by step, when a service that uses Ranvier is in trouble
---

For whoever is on call. Every procedure here was tried on the
[small shop](https://github.com/ranvier-rs/ranvier/tree/main/examples/reference), which you can start with Docker to
practice. The commands are those of [`ranvier ops`](/guides/terminal/). Anything that concerns one execution, a schedule,
or the store can also be done in [Studio](/guides/studio/).

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com RANVIER_INSPECTOR_TOKEN=…
```

## Symptoms

| Symptom | Section |
|---|---|
| `ranvier.execution.held` is above 0, or someone got an [alert](/guides/stopped/#getting-notified) | [An execution waits for an operator](#an-execution-waits-for-an-operator) |
| Many executions failed for the same reason | [Another system was down](#another-system-was-down) |
| `ranvier.execution.late` is above 0, or executions stay `ready` | [Executions do not progress](#executions-do-not-progress) |
| `/readyz` returns 503 | [The database is unreachable](#the-database-is-unreachable) |
| A process crashed | [A process crashed (usually nothing to do)](#a-process-crashed) |
| A new version causes problems | [Rolling back](#rolling-back) |
| The database was restored from a backup | [After restoring a backup](#after-restoring-a-backup) |
| `ranvier ops audit-check` exits with 1 | [The audit log was changed](#the-audit-log-was-changed) |

If things get worse while you investigate, first switch the store to `stopped`. This does not shut down the database: no
new step starts in any process, and nothing is lost:

```sh
ranvier ops mode stopped --reason 'the bank charges twice'
ranvier ops mode open --reason 'the bank has repaired it'
```

With `draining` instead of `stopped`, executions already under way continue, and no new ones are accepted. In Studio,
both modes are on the **Runners** page.

## An execution waits for an operator

1. Find it, and see why it stopped:

   ```sh
   ranvier ops list --state held
   ranvier ops show 4f5a8dbe-…
   ```

2. Ask the other system what happened. `show` displays the idempotency key that the step sent. For the bank of the small
   shop:

   ```sh
   curl localhost:3001/payments -H "authorization: Bearer $(cat secrets/bank.token)"
   ```

   Do not guess. If nobody can confirm it today, leave the execution as it is: it waits as long as needed.
3. Decide with one of the commands that `show` prints. Fill in the reason, and for `happened`, the value the step would
   have returned.

   | What happened in the other system | Command |
   |---|---|
   | It happened | `happened`, and the execution continues |
   | It did not happen, and it is worth another try | `run-again` |
   | It did not happen, and it should not be tried again | `did-not-happen`, and the earlier steps are undone |
   | It was fixed by hand, and nothing should be done or undone | `close` |

4. If a second person has to approve, the output shows the command for them. They inspect the execution with `show`
   first.

[Handling stopped executions](/guides/stopped/) explains each of these options.

## Another system was down

A step that returns `Failure::temporary` has had no side effect. When its retries are used up, the earlier steps are
undone and the execution has failed. Nothing is left to repair. Restart the executions that are still wanted, each with a
new ID:

```sh
ranvier ops list --state failed --workflow order
ranvier ops show 4f5a8dbe-…
ranvier ops restart 4f5a8dbe-… 0f3c9a57-… --revision 13 --reason 'the bank is back'
```

Give the new ID to whoever is waiting for the result. In the small shop, only the customer's browser knows the IDs, so
customers simply order again.

If the step is safe to repeat and got no response, the executions are held instead. Then `run-again` needs no second
person. For many executions, use the `--json` output:

```sh
ranvier ops list --state held --workflow order --limit 100 --json |
  jq -r '.items[] | "\(.id) \(.revision) \(.step)"' |
  while read -r id revision step; do
    ranvier ops run-again "$id" "$step" --revision "$revision" --reason 'the bank is back'
  done
```

If this happens often, let the step retry for longer: that needs [no new version](/guides/changing/).

## Executions do not progress

1. `ranvier ops store`: is it `stopped`? Then someone stopped it, and the output shows who and why.
2. `ranvier ops runners`: is any runner alive, and when was it last seen? If there is none, check the service's logs.
3. `ranvier ops check`: can the runners continue the executions that are there? For each one they cannot, it prints the
   reason. Usually the workflow version that started it is missing, or a key is: deploy a build that has it again.
4. `ranvier ops show` on one of them: is it `paused`, or waiting for something? Signals come from your own service.

## The database is unreachable

The only thing to do is to bring the database back. `/readyz` returns 503, so that no traffic is routed to the service,
while `/livez` stays at 200: do not restart the processes. Steps that are under way finish, and their results are saved
once the database responds. If it was unreachable for more than 30 seconds, another process may have taken this one for
dead: a step then waits for an operator until its own process has saved its result.

Once the database is back, the service is ready again within seconds. Then check `ranvier ops list --state held`.

## A process crashed

Another process continues its executions, or the same one does once it has restarted. A step that is safe to repeat is
run again, a step's database transaction was rolled back, and any other step that was under way
[waits for an operator](#an-execution-waits-for-an-operator). If the same step has crashed the process three times, its
execution is held, so that the others can continue.

## Before deploying a new version

Run these with the new build, against the production database, before the first new process starts:

```sh
ranvier ops plans --json > running.json
my-service plans > new.json
ranvier schematic diff running.json new.json   # what changed
my-service check                               # which executions could not continue
```

Give each process as much time to shut down as it reports when it starts (`the end can take this long`). `check` also
finds keys that the new processes are missing.

## Rolling back

Deploy the previous build. It leaves alone what the newer one started, and `ranvier ops check` lists those executions. If
the older code can continue them, tell it so with `my-service prefer order`. Otherwise these executions wait for the next
version. [Read more](/guides/changing/#rolling-back).

## Holding a schedule

```sh
ranvier ops schedules
ranvier ops hold-schedule tidy --reason 'we count by hand tonight'
ranvier ops release-schedule tidy
```

The hold applies in all processes, even after they restart. Runs that were due in the meantime are not made up later.

## After restoring a backup

1. Stop all processes, and restore the database.
2. Before any process starts, set the store to `stopped` and hold the schedules with SQL. Then start the processes, and
   compare the executions with what the other systems say. The statements and what to check are in
   [After a backup was restored](/guides/changing/#after-restoring-a-backup).
3. Open the store, and release the schedules one by one.

## A key or a token was leaked

| What leaked | What to do |
|---|---|
| The token of an operator, of Studio, or of a tool | Remove it from the credentials, and restart the service. `ranvier ops audit --subject kim` shows what was done with it |
| The journal encryption key | [Switch to a new key](/guides/secrets/#rotating-keys). What is already written stays encrypted with the old key: delete those executions [as soon as you can](/guides/database/#deleting-old-executions) |
| The audit log key | Switch to a new key, and keep the old one for checking. From then on, only an [anchor](/guides/audit/#verifying-the-log) proves what was sealed before |

## The audit log was changed

`audit-check` lists the seals that do not verify. Someone with access to the database has changed or deleted something:
treat it as a security incident, not as a bug to fix. Keep a copy of the database as it is, find out who could write to
it, and compare with the latest [archive](/guides/audit/#archiving-old-entries) or [anchor](/guides/audit/#verifying-the-log).

If the check reports entries that have not been sealed for a long time, the process that seals them is not running, or
cannot reach the database. Its log shows which.
