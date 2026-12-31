---
title: Migrating from 0.59
description: Renamed APIs, changed behavior, and what to do with executions that are still running
---

0.60 is a rewrite from scratch. It solves the same problems as 0.59 with a new API: none of the types and macros of 0.59
remain, and 0.60 cannot read a 0.59 journal. This is not a simple dependency update. You rewrite your workflows, which
makes them shorter, and let the old executions finish first.

You need Rust 1.94, and PostgreSQL 15 if you keep a journal. The Redis store has been removed.

## Crates

| 0.59 | 0.60 |
|---|---|
| `ranvier-core`, `ranvier-runtime`, `ranvier-macros` | `ranvier`. There are no macros |
| `ranvier` with its feature `persistence-postgres` | `ranvier` with `postgres` |
| `ranvier-http` | `ranvier-http`, or `ranvier::http` with the feature `http` of `ranvier` |
| `ranvier-openapi`, `ranvier-inspector`, `ranvier-observe`, `ranvier-audit` | The same names |
| `ranvier-cli` | The same name. The 0.60 CLI does not work with a 0.59 Inspector, nor the 0.59 CLI with a 0.60 Inspector |

`ranvier` uses `sqlx` 0.9. If your application still uses 0.8, wrap the SQL queries it builds at run time in
`sqlx::AssertSqlSafe`.

## Renamed APIs

| 0.59 | 0.60 |
|---|---|
| `Transition`, `#[transition]` | A step: an async function that receives `Cx<App>` and the value of the previous step, and returns `Result<Out, Failure>` |
| `Axon::new("order").then(…)` | `Flow::new("order").step("charge", charge)….build()`, which returns a `Workflow` |
| `Resources` | Your application. Every step accesses it through `Cx` |
| `Bus` | Removed. What a step needs is in its input or in the application |
| `Outcome::Next(value)` | `Ok(value)` |
| `Outcome::Fault(error)` | `Err(Failure::refused(…))`, or [another `Failure`](/start/#a-step) |
| `Outcome::effect_unknown()` | `Err(Failure::unknown(…))` |
| `Outcome::Branch`, `branch` | [`choose`](/guides/larger/#choosing-a-branch) |
| `Outcome::Jump` | `each` to loop over a list. For everything else, a step that starts the next execution |
| `Outcome::Emit` | A row that a step writes in its transaction, or [another workflow](/guides/larger/#starting-a-child-workflow) |
| `parallel` | `all`. Each branch is a workflow with its own types |
| `then_compensated(step, undo)`, `SagaPolicy` | `.step("charge", charge).undo(refund)`. Undoing is always enabled |
| `then_with_retry`, `then_with_timeout` | `.retry(…)`, `.timeout(…)` |
| `with_dlq_policy`, a sink | An execution that is [held](/guides/stopped/), and a workflow that [sends a notification](/guides/stopped/#getting-notified) |
| `execute(input, &resources, &mut bus)` | `client.start(…)` to let any process with a runner execute it, or `local.run(…)` to wait for the result |
| `PersistenceStore` | `PgStore` or `MemoryStore`. Every execution has a journal |
| `StreamingAxon` | [A stream](/guides/streams/), which can have steps before and after it |
| `Schematic` | The workflow definition, which you inspect with `plans` and `ranvier schematic diff` |

For HTTP:

| 0.59 | 0.60 |
|---|---|
| `Ranvier::http().bind(…).get(path, axon)` | `Routes::new().get(path, handler)`, and `Server::bind(address, routes)` |
| A workflow behind every route | An async function, which starts a workflow if there is one to start |
| `RouteSpec` | `Route`. The signature of the handler defines what a route reads and returns |
| `get_json_out`, `post_validated_json_out`, and the others | `get`, `post`, and so on, with `Json<T>` or `Valid<Json<T>>` as argument and return type |
| `AuthGuard`, `IamPolicy` | [Your own extractor](/guides/signing-in/), a handler argument that identifies the user |
| `IdempotencyGuard` | [`Idempotency`](/guides/twice/), or simply the ID of the execution |
| `ErrorBody` | `Problem`. If your clients expect the old format, [a layer](/guides/http/#handlers-are-functions) can write it |
| `layer`, `fallback_service` | `layer`, `service` |

## Changed behavior

- **An error says whether the side effect happened.** In 0.59, every fault undid the steps before it. Now only a
  refusal does. Go through every place that returned `Fault`, and ask whether the operation may have happened anyway. A
  request that got no response is `Failure::unknown`, and an operator decides.
- **An interrupted step is not run again automatically.** If it is safe to run twice, mark it with `.repeatable()`. If it
  only writes to the database, make it a [`step_tx`](/guides/database/#database-steps), whose writes take effect exactly once.
- **An undo function receives the input and the return value of its step.** It does not have to find out what there is to
  undo. If one undo fails, the others still run, and then the execution waits for an operator. There is no separate list
  of incomplete cleanups to check: `explain` shows them.
- **A step receives only what the previous step returned.** Anything you put on the bus for a later step now has to be
  part of that value.
- **Errors are plain strings.** If your program has to tell cases apart, return an enum as a value and branch on it with
  `choose`.
- **Starting twice with the same ID creates one execution.** Use an ID that belongs to the business object, such as the
  order number.
- **The Inspector always requires credentials**, even on your own computer.

## Migration steps

1. Rewrite the workflows, and [test](/guides/testing/) them by letting the process crash at every write.
   [Getting started](/start/) has an order with a payment, which covers what `saga-compensation` did in 0.59.
2. Rewrite the routes. Compare the OpenAPI documents of both versions to see whether anything changes for your clients.
3. Let the old executions finish. Stop starting new ones, and check with `ranvier ops open` of 0.59 until none are left.
   Resolve those that need an operator now, because 0.60 cannot see them.
4. Deploy 0.60. Give its journal a table prefix that no 0.59 table uses. Both journals can be in the same database, but
   0.60 cannot take over the tables of 0.59.
5. Keep the old tables for as long as you need the history. Nothing reads them any more.

If you cannot stop starting new executions, run both versions side by side: the new version takes all new work, and the
old one only finishes what it already has.
