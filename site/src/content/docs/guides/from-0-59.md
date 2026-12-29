---
title: Coming from 0.59
description: What has another name now, what means something else, and what to do with executions that have not ended
sidebar:
  order: 21
---

0.60 is written anew. It does the same thing as 0.59, with other code: no type and no macro of 0.59 is there any more, and
0.60 does not read a journal of 0.59. So this is not an update of a dependency. You write your workflows again, which
makes them shorter, and let the old ones end first.

You need Rust 1.94, and PostgreSQL 15 if you keep a journal. The store in Redis is gone.

## Which crate

| 0.59 | 0.60 |
|---|---|
| `ranvier-core`, `ranvier-runtime`, `ranvier-macros` | `ranvier`. There is no macro |
| `ranvier` with its feature `persistence-postgres` | `ranvier` with `postgres` |
| `ranvier-http` | `ranvier-http`, or `ranvier::http` with the feature `http` of `ranvier` |
| `ranvier-openapi`, `ranvier-inspector`, `ranvier-observe`, `ranvier-audit` | The same names |
| `ranvier-cli` | The same name. A CLI of 0.60 does not talk to an Inspector of 0.59, nor the other way round |

`ranvier` uses `sqlx` 0.9. If your application has 0.8, its queries that are put together at run time need
`sqlx::AssertSqlSafe` around them.

## What has another name

| 0.59 | 0.60 |
|---|---|
| `Transition`, `#[transition]` | A step: an async function that gets `Cx<App>` and the value of the step before, and gives `Result<Out, Failure>` |
| `Axon::new("order").then(…)` | `Flow::new("order").step("charge", charge)….build()`, a `Workflow` |
| `Resources` | Your application, which every step reaches through `Cx` |
| `Bus` | Nothing. What a step needs is in the value it gets or in the application |
| `Outcome::Next(value)` | `Ok(value)` |
| `Outcome::Fault(error)` | `Err(Failure::refused(…))`, or [another one](/start/#a-step) |
| `Outcome::effect_unknown()` | `Err(Failure::unknown(…))` |
| `Outcome::Branch`, `branch` | [`choose`](/guides/larger/#choosing-a-way) |
| `Outcome::Jump` | `each` goes through a list. For everything else, a step that starts the next execution |
| `Outcome::Emit` | A row that a step writes in its transaction, or [another workflow](/guides/larger/#another-workflow) |
| `parallel` | `all`, whose lanes are workflows with types of their own |
| `then_compensated(step, undo)`, `SagaPolicy` | `.step("charge", charge).undo(refund)`. Undoing is always on |
| `then_with_retry`, `then_with_timeout` | `.retry(…)`, `.timeout(…)` |
| `with_dlq_policy`, a sink | An execution that is [held](/guides/stopped/), and a workflow that [tells of trouble](/guides/stopped/#being-told-of-it) |
| `execute(input, &resources, &mut bus)` | `client.start(…)` for any process that has a runner, or `local.run(…)` to wait for the end |
| `PersistenceStore` | `PgStore` or `MemoryStore`. Every execution has a journal |
| `StreamingAxon` | [A stream](/guides/streams/), which can have steps before and after it |
| `Schematic` | The definition, with `plans` and `ranvier schematic diff` |

And over HTTP:

| 0.59 | 0.60 |
|---|---|
| `Ranvier::http().bind(…).get(path, axon)` | `Routes::new().get(path, handler)`, and `Server::bind(address, routes)` |
| A workflow behind every route | An async function, which starts a workflow if there is one to start |
| `RouteSpec` | `Route`. What a route reads and answers is in the signature of its handler |
| `get_json_out`, `post_validated_json_out` and the others | `get`, `post` and so on, with `Json<T>` or `Valid<Json<T>>` as an argument and an answer |
| `AuthGuard`, `IamPolicy` | [An argument of your own](/guides/signing-in/) that knows the user |
| `IdempotencyGuard` | [`Idempotency`](/guides/twice/), or simply the id of the execution |
| `ErrorBody` | `Problem`. If your clients know the old form, [a layer](/guides/http/#a-handler-is-a-function) can write it |
| `layer`, `fallback_service` | `layer`, `service` |

## What means something else

- **An error says what became of the effect.** In 0.59 every fault undid the steps before it. Now only a refusal
  does. Go through every place that gave `Fault`, and ask whether the thing may have happened anyway: a request without an
  answer is `Failure::unknown`, and a person decides.
- **A step that was cut off is not done again by itself.** If it may be done twice, say `.repeatable()`. If it
  only writes to the database, make it a [`step_tx`](/guides/database/), which is done exactly once.
- **An undo gets what the step got and what it gave.** It does not have to find out what there is to undo. If one does
  not work, the others are done all the same, and then the execution waits for a person. There is no list of incomplete
  cleanups to look at: `explain` says it.
- **What a step gives is all that the next one gets.** What it put on the bus for a later step has to be in the
  value.
- **Errors are texts.** What a program has to tell apart is a value: give an enum and `choose`.
- **Starting twice with one id is one execution.** Take an id that belongs to the thing, such as the number of the
  order.
- **The Inspector has no mode without credentials**, also not on your own computer.

## Which order to go in

1. Write the workflows again, and [test](/guides/testing/) them by letting the process die at every
   write. [Getting started](/start/) has an order with a payment, which is what `saga-compensation` of 0.59 was.
2. Write the routes again. The OpenAPI document of both versions says whether your clients notice a
   difference.
3. Let the old executions end: start no more of them, and look with `ranvier ops open` of 0.59 until nothing is there.
   What needs a person needs one now, because 0.60 does not know it.
4. Deploy 0.60. Give its journal a prefix that no table of 0.59 has. Both can be in one database, but not one after the
   other in the same tables.
5. Keep the old tables as long as you have to be able to say what happened. Nothing reads them any more.

If you cannot stop starting new ones, run both versions next to each other: the new one takes what is new, and the old one only
finishes what it has.
