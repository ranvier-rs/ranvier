# Known Issues — 0.59.x

0.59 is the latest published release. The next one, 0.60, is written anew, and
until it is out **the defects on this page are not fixed in 0.59.x**. A newly
reported vulnerability is judged on its own ([Security Policy](SECURITY.md)).
This page says what goes wrong and what to do about it. The defects and the ways around them are held by
tests in this repository: `known_issues.rs` in
[`runtime/tests`](../runtime/tests/known_issues.rs),
[`http/tests`](../http/tests/known_issues.rs) and
[`extensions/inspector/tests`](../extensions/inspector/tests/known_issues.rs).

| # | What goes wrong | Affects you if |
|---|---|---|
| [1](#1-a-page-of-another-site-can-send-json-requests) | A page of another site can send JSON requests | browsers sign in to your API with a cookie, or your API trusts the network it is on |
| [2](#2-a-panic-undoes-the-steps-before-it) | A panic undoes the steps before it, although nobody knows whether the panicking step took effect | you use compensations |
| [3](#3-compensate_with-never-runs) | `compensate_with` never runs | you call it |
| [4](#4-a-diagnosis-names-the-wrong-step-for-an-open-external-compensation) | A diagnosis names the wrong step | you use a `CompensationHandle` and `diagnose`, the Inspector or the CLI |
| [5](#5-compensations-that-are-left-out) | Some compensations are left out | you combine compensations with `parallel`, `CleanupBudget` or a migration |
| [6](#6-an-inspector-without-a-token-lets-anyone-in) | An Inspector without a token lets anyone in, and listens on every address | you start the Inspector in the development profile, which is the default, without a token |
| [7](#7-a-jump-to-an-unknown-node-is-dropped) | A jump to an unknown node is dropped, and the execution goes on | you write `Intervention`s yourself |

## 1. A page of another site can send JSON requests

Routes that take JSON decode the body whatever its `Content-Type` is. A browser
lets any page send a `text/plain` body to your API without asking it first, and
unless `SameSite` forbids it, adds the cookies of the person who is signed in.
Such a page can therefore start your workflows in that person's name. It cannot
read the answer.

A `SameSite` cookie is not enough: a page on another subdomain, such as
`blog.example.com` for `app.example.com`, counts as the same site.
API keys and bearer tokens that your own code puts into a header are not
affected, because a browser does not add them by itself.

**What to do:** add this layer. It refuses a request that changes something if
it comes from a page you do not know, or if its body does not say that it is JSON.

<!-- docs-snippet excerpt ranvier/http/tests/known_issues.rs -->

```rust
use http::{Method, Request, Response, StatusCode, header};
use http_body::Body as _;
use ranvier_http::Body;

/// The origins whose pages may change state, your own site included.
const ALLOWED_ORIGINS: &[&str] = &["https://app.example.com"];

pub fn refuse_forged_requests(request: &mut Request<Body>) -> Result<(), Response<Body>> {
    // A `GET` route must not change anything: this check does not cover it.
    if [Method::GET, Method::HEAD, Method::OPTIONS].contains(request.method()) {
        return Ok(());
    }
    let headers = request.headers();
    // Browsers name the page a request comes from; other clients send no `Origin`.
    let origin_allowed = headers
        .get_all(header::ORIGIN)
        .iter()
        .all(|origin| ALLOWED_ORIGINS.iter().any(|allowed| origin == allowed));
    // A page of another site cannot send this type without asking first (CORS preflight).
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"));

    let status = if !origin_allowed {
        StatusCode::FORBIDDEN
    } else if !is_json && !request.body().is_end_stream() {
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    } else {
        return Ok(());
    };
    let mut refusal = Response::new(Body::empty());
    *refusal.status_mut() = status;
    Err(refusal)
}
```

<!-- docs-snippet
use ranvier_http::prelude::*;
use tower_http::cors::CorsLayer;
fn refuse_forged_requests(_: &mut http::Request<ranvier_http::Body>) -> Result<(), http::Response<ranvier_http::Body>> { Ok(()) }
fn _example(ingress: HttpIngress<()>, cors: CorsLayer) {
@@block@@
}
-->

```rust
use tower_http::validate_request::ValidateRequestHeaderLayer;

let ingress = ingress
    .layer(ValidateRequestHeaderLayer::custom(refuse_forged_requests))
    .layer(cors); // if you have one: the layer added last sees the request first
```

It needs `http = "1"`, `http-body = "1"` and `tower-http = "0.7"` with the
feature `validate-request`. A route that takes a form or an upload needs its
content type allowed as well; the check of the origin protects it. A `GET` route
that changes something is not protected: make it a `POST`.

## 2. A panic undoes the steps before it

When a step panics, its effect may or may not have happened. With a trace store
the execution should stop there and wait for you. Instead it is treated as a
failed step: with `SagaPolicy::Enabled` the steps before it are undone, and an
external compensation (`CompensationHandle`) runs. A payment that went through
can so end up without the order it was for. The report is `Unconfirmed`, and the
intent of the step stays open.

If the error type of the workflow cannot be deserialized from a string, nothing
is undone.

**What to do:** in a step whose effect must not be guessed, catch the panic and
return `Outcome::effect_unknown()`. The execution then stops without undoing
anything, and a diagnosis asks you to confirm that step. Do not return a
`Fault`: it undoes the steps before it as well.

<!-- docs-snippet
use ranvier_core::prelude::*;
struct Charge;
struct Receipt;
async fn charge_card(_: &Charge) -> Result<Receipt, String> { Ok(Receipt) }
async fn _example(order: Charge) -> Outcome<Receipt, String> {
@@block@@
}
-->

```rust
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;

match AssertUnwindSafe(charge_card(&order)).catch_unwind().await {
    Ok(Ok(receipt)) => Outcome::next(receipt),
    Ok(Err(refused)) => Outcome::fault(refused),
    Err(_panic) => Outcome::effect_unknown(),
}
```

## 3. `compensate_with` never runs

A compensation attached with `compensate_with` appears in the Schematic, and
nothing ever calls it.

**What to do:** use `then_compensated(step, compensation)` together with
`SagaPolicy::Enabled`. It runs the compensation when a later step fails. It also
runs it when the step itself returns a `Fault`, so the compensation has to cope
with an effect that did not happen.

## 4. A diagnosis names the wrong step for an open external compensation

When the hook of a `CompensationHandle` fails or is cut off, its intent stays
open. `diagnose`, and with it the Inspector and the CLI, then recommends
`confirm_external` with a step that has nothing to do with it:

- after a cancellation, a **later step of the workflow** that never started. It
  is shown as interrupted, and as `rerun_safe` if you declared that step so;
- after a fault, a step number the workflow does not have.

**What to do:** before you act on `confirm_external`, read the last record of
the journal. If its `node_id` is `external-compensation`, the open effect is the
compensation, not a step: check whether it happened, and settle it with the
operator action `record_compensation`.

```sql
-- ranvier_persistence is the default table prefix
SELECT event_sequence, event_type, step, node_id, outcome_kind,
       to_timestamp(timestamp_ms / 1000.0) AS recorded_at
FROM ranvier_persistence_v2_events
WHERE trace_id = 'order-1'
ORDER BY event_sequence DESC
LIMIT 5;
```

With another store, look at the last of the `events` that
`PersistenceStore::load` returns.

## 5. Compensations that are left out

| When | What happens | What to do |
|---|---|---|
| A step of a `parallel` section finished and a later step fails | The step is not undone, and the cleanup report does not mention it | Put steps that have to be undone one after another, with `then_compensated` |
| A `CleanupBudget` runs out while the compensation of the failing step runs | The steps before it are not undone, and the trace is completed as a plain fault that nothing lists as open | Check `report.cleanup()` for steps that are `InProgress`. In the store, look for events with the outcome kind `CompensationIncomplete` |
| A trace is moved to a new version with `MigrationStrategy::MigrateActiveNode` or `FallbackToNode` and a later step fails | The steps that ran in the old version are not undone | Let executions with compensations finish in the old version: `MigrationStrategy::CompleteOnOldVersion` |

`report.cleanup()` also says too much: a step added with plain `then`, which has
nothing to undo, is listed as `MissingHandler`, and `is_complete()` is then
`false` although everything was undone. Look at the outcomes of the steps, not
only at `is_complete()`.

## 6. An Inspector without a token lets anyone in

In the development profile, which is the default, the Inspector asks for no
credentials unless you give it a token. Whoever can reach its port can read what
it shows. If it was given the workflow (`with_state_inspector`), they can also
write a jump to another step into the journal of an open execution, through
`POST /api/v1/state/:trace_id/resume`. The execution follows it when it goes on:
a step is left out, or done again.

- Without a bind address, `Inspector::serve` listens on `0.0.0.0`: that is
  everyone on your network. `validate(..)?.serve()` listens on `127.0.0.1`.
- **`127.0.0.1` is not enough.** The development profile allows requests from
  pages of every site, so any page open in a browser on the same machine can do
  the same.

**What to do:** give the Inspector a token and an address, on your own machine
too: `.with_bearer_token(token)` and
`.with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))`. The production profile
does not start without credentials, unless `allow_unauthenticated()` says so.

## 7. A jump to an unknown node is dropped

If the `target_node` of a stored `Intervention` is not a node of the workflow,
the runtime logs a warning and continues the execution as if there were no
intervention: the step you wanted to pass over runs.

**What to do:** take the id from `axon.schematic().nodes` of the version that
runs the trace, and compare before you save the intervention.

## Limits that are not defects

- **A compensation is not exactly-once.** The hook may have run without a
  recorded result, for example after a crash. It is not run again: the trace is
  blocked with `PendingIntent` until you settle it. Make the hook idempotent and
  pass `CompensationContext::intent_sequence` to the provider as the key.
- **Nothing is replayed or retried by itself.** Writes to the store are not
  retried, and a stream that is dropped before its end leaves its intent open.
- **Streams held for recovery live in memory.** After a restart only the trace
  store is left.
- **Servers.** Several processes can share a trace with PostgreSQL 16 or later,
  or with a single Redis node of 7.4 or later. `InMemoryPersistenceStore` works
  within one process.
- **Traces of 0.51 and earlier are refused.** They are not migrated.

The page of 0.51.x is in
[its tag](https://github.com/ranvier-rs/ranvier/blob/v0.51.1/docs/KNOWN_ISSUES.md).
