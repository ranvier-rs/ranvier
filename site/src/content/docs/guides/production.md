---
title: Preparing for production
description: Keep a service from starting in production with settings that are only meant for development
---

Some settings are fine for trying things out but unsafe in production: an in-memory store, a test account, a key copied
from an example. `startup::check` asks each part of your application about such settings and reports all of them at
once. What happens next is up to you. In production, refuse to start:

```rust title="examples/operate/src/service.rs" items="parts"
/// What runs, if this configuration allows the service to start.
pub(crate) fn parts<S: Store>(
    client: &Client<S>,
    config: &Config,
    operators: Credentials,
) -> std::result::Result<(Runner<S, ()>, Inspector<S>), Report> {
    let runner = Runner::new(client, (), Flows::new().with(refund()));
    let inspector = Inspector::new(client, operators).runner(runner.handle());
    let parts: [&dyn Reviewed; 3] = [&runner, &inspector, config];
    startup::check(config.profile, &parts, &config.accepted)?;
    Ok((runner, inspector))
}
```

Ranvier never calls `startup::check` for you, and it reads no files or environment variables. You decide where `profile`
comes from:

| `Profile` | Behavior |
|---|---|
| `Development` | Never fails. The report still lists what would block a production start |
| `Production` | Fails if any finding has not been accepted |

## Built-in checks

| ID | Reported by | Meaning |
|---|---|---|
| `memory-store` | `Client`, `Runner` | The store is in memory, so the journals are lost when the process exits. This cannot be accepted |
| `short-grace` | `Runner` | A step that must not be repeated can take longer than the shutdown grace period. If the process exits during that step, the step waits for an operator |
| `silent-trouble` | `Runner` | No workflow [sends alerts](/guides/stopped/#getting-notified) about failed or held executions, so nobody finds out |
| `delegated-approval` | `Inspector` | A credential can [approve on behalf of other people](/guides/operators/#acting-for-people) |

Your application knows more about its own settings. Implement the `Reviewed` trait on your own types, and pass them to
the check as well:

```rust title="examples/operate/src/service.rs" items="Config"
#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// Settings that do not belong in production, but that somebody takes responsibility for.
    #[serde(default)]
    pub(crate) accepted: Vec<Accepted>,
}
```

A `Finding::fatal` cannot be accepted. In the text of a finding, say what is wrong but not the value itself: the report
goes into the logs.

## Accepting findings

Sometimes there is a good reason to start anyway. Then someone takes responsibility for a finding until a set date:

```json
{
  "id": "silent-trouble",
  "owner": "kim",
  "reason": "somebody looks at the list every morning until the messages work",
  "until": "2027-03-31"
}
```

After that date (in UTC), the application refuses to start again. Read the report from time to time, not only when the
check fails: it also lists everything that has been accepted. A service that is already running does not stop when the
date passes.
