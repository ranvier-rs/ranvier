---
title: Runbook
description: What to look at and what to do when a service with Ranvier is in trouble, step by step
sidebar:
  order: 18
---

For whoever is called at night. Each of these was done with the
[small shop](https://github.com/ranvier-rs/ranvier/tree/next/examples/reference), which you can start with Docker to practise.
The commands are those of [`ranvier ops`](/guides/terminal/). Everything that is about one execution, a schedule or the
store you can also do in [Studio](/guides/studio/).

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com RANVIER_INSPECTOR_TOKEN=…
```

## Which one is it?

| You see | Go to |
|---|---|
| `ranvier.execution.held` is more than 0, or somebody was [told of trouble](/guides/stopped/#being-told-of-it) | [An execution waits for a person](#an-execution-waits-for-a-person) |
| Many executions have failed with the same reason | [Another system was away](#another-system-was-away) |
| `ranvier.execution.late` is more than 0, or executions stay `ready` | [Nothing goes on](#nothing-goes-on) |
| `/readyz` answers with a 503 | [The database is away](#the-database-is-away) |
| A process has died | [Usually nothing](#a-process-has-died) |
| A new version makes trouble | [Going back](#going-back) |
| The database was restored from a backup | [After a backup](#after-a-backup) |
| `ranvier ops audit-check` ends with 1 | [The audit log is not as it was](#the-audit-log-is-not-as-it-was) |

If it gets worse while you look, stop the store first. No step begins any more, in any process, and nothing is lost:

```sh
ranvier ops mode stopped --reason 'the bank charges twice'
ranvier ops mode open --reason 'the bank has repaired it'
```

`draining` instead of `stopped` lets what is there go on, and takes nothing new. In Studio both are on the page Runners.

## An execution waits for a person

1. Find it, and see why:

   ```sh
   ranvier ops list --state held
   ranvier ops show 4f5a8dbe-…
   ```

2. Ask the other system what has happened. `show` has the key that the step has sent it. The bank of the small shop:

   ```sh
   curl localhost:3001/payments -H "authorization: Bearer $(cat secrets/bank.token)"
   ```

   Do not guess. If nobody can say it today, leave the execution as it is: it waits as long as it takes.
3. Decide with one of the commands that `show` has. Fill in the reason, and for `happened` what the step would have
   answered.

   | It | |
   |---|---|
   | has happened | `happened`, and the execution goes on |
   | has not happened, and it is worth another try | `run-again` |
   | has not happened, and it is over | `did-not-happen`, and what was done before is undone |
   | was put right by hand, and nothing should be done or undone | `close` |

4. If another person has to approve it, the answer has the command for them. They look at it with `show` first.

[When an execution stops](/guides/stopped/) says more about each of these.

## Another system was away

A step that says `Failure::temporary` has done nothing. When its attempts are used up, what was done before is undone, and
the execution has failed. Nothing is left to repair. Start those again that somebody still wants, each with a new id:

```sh
ranvier ops list --state failed --workflow order
ranvier ops show 4f5a8dbe-…
ranvier ops restart 4f5a8dbe-… 0f3c9a57-… --revision 13 --reason 'the bank is back'
```

Tell whoever waits for it the new id. In the small shop only the browser of the customer knows the ids, so there they
order again.

If the step may be repeated and did not get an answer, the executions are held instead. `run-again` needs nobody else
then. For many of them, take the output of `--json`:

```sh
ranvier ops list --state held --workflow order --limit 100 --json |
  jq -r '.items[] | "\(.id) \(.revision) \(.step)"' |
  while read -r id revision step; do
    ranvier ops run-again "$id" "$step" --revision "$revision" --reason 'the bank is back'
  done
```

If this happens often, let the step try for longer: that needs [no new version](/guides/changing/).

## Nothing goes on

1. `ranvier ops store`: is it `stopped`? Somebody has done that, and it says who and why.
2. `ranvier ops runners`: is a runner there, and when was it seen last? Without one, look at the log of the service.
3. `ranvier ops check`: can the runners go on with what is there? For each execution that they cannot, it says why. Usually
   a version is missing that began it, or a key: deploy that one again.
4. `ranvier ops show` of one of them: is it `paused`, or does it wait for something? A signal comes from your own service.

## The database is away

There is nothing to do but to bring it back. `/readyz` is a 503, so that nobody is sent there, and `/livez` stays a 200: do
not start the processes anew. Steps that are under way finish, and their results are written when the database answers. If
it was away for longer than 30 seconds, another process may have taken this one for dead: a step then waits for a person,
until its own process has written what came of it.

When it is back, the service is ready again within seconds. Then look at `ranvier ops list --state held`.

## A process has died

Another one goes on with its executions, or the same one when it is there again. A step that may be repeated is
repeated, a transaction was rolled back, and any other step that was under way
[waits for a person](#an-execution-waits-for-a-person). If the same step has killed the process three times, its execution
is held, so that the others can go on.

## Before a new version

With the new build, against the database in production, before the first new process starts:

```sh
ranvier ops plans --json > running.json
my-service plans > new.json
ranvier schematic diff running.json new.json   # what has changed
my-service check                               # what could not go on
```

Give a process the time to stop that it says when it starts (`the end can take this long`). `check` also finds a key that
the new processes do not have.

## Going back

Start the build before. It does not touch what began with the newer one, and `ranvier ops check` lists that. If the old code
can go on with it, say so with `my-service prefer order`. Otherwise these executions wait for the next version.
[More about it](/guides/changing/#going-back).

## A schedule must not start

```sh
ranvier ops schedules
ranvier ops hold-schedule tidy --reason 'we count by hand tonight'
ranvier ops release-schedule tidy
```

It holds in all processes, also after they were started anew. What was due in the meantime is not made up for.

## After a backup

1. Stop all processes, and restore the database.
2. Before one of them starts, stop the store and hold the schedules with SQL. Then start them, and compare. The
   statements and what to look at are in [After a backup was restored](/guides/changing/#after-a-backup-was-restored).
3. Open the store, and release the schedules one by one.

## A key or a token has got out

| | |
|---|---|
| The token of an operator, of Studio or of a tool | Take it out of the credentials, and start the service anew. `ranvier ops audit --subject kim` says what was done with it |
| The key of the journals | [Take a new one](/guides/secrets/#a-new-key). What is written keeps the old key: delete it [as soon as you can](/guides/database/#deleting) |
| The key of the audit log | A new one, and the old one stays to check with. From then on only an [anchor](/guides/audit/#the-proof) proves what was sealed before |

## The audit log is not as it was

`audit-check` names the seals that are wrong. Somebody with access to the database has changed or deleted something:
that is not a defect to repair. Keep a copy of the database as it is, look at who could write to it, and compare with
the last [archive or anchor](/guides/audit/#keeping-it).

If it says that entries are not sealed for a long time, the process that seals them does not run, or cannot reach the
database. Its log says which.
