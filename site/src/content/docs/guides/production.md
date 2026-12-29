---
title: Before production
description: Do not start with a configuration that is only for trying things out
sidebar:
  order: 20
---

Some configurations are good for trying things out and bad for everybody else: a store that forgets, a test account, a
key from an example. `startup::check` asks each part of your application for such things and says all of them at once.
You decide what happens then. For production, do not start:

```rust title="examples/operate/src/service.rs" items="parts"
/// What runs, if the service may start with this configuration.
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

Nothing calls it for you, and it reads no files or variables. Where `profile` comes from is your decision:

| `Profile` | |
|---|---|
| `Development` | It never fails. The report says what would be in the way |
| `Production` | It fails if something is in the way that nobody has accepted |

## What is found

| Id | From | |
|---|---|---|
| `memory-store` | `Client`, `Runner` | The journals are gone with the process. Nobody can accept this |
| `short-grace` | `Runner` | The process ends sooner than a step with an effect may take. That step then waits for a person |
| `silent-trouble` | `Runner` | No workflow is there for [trouble](/guides/stopped/#being-told-of-it), so nobody hears of it |
| `delegated-approval` | `Inspector` | A credential can [approve in the name of others](/guides/operators/#acting-for-people) |

Your application knows more about itself. Whatever implements `Reviewed` can be asked too:

```rust title="examples/operate/src/service.rs" items="Config"
#[derive(Deserialize)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) bank: String,
    /// What somebody answers for, although it does not belong into production.
    #[serde(default)]
    pub(crate) accepted: Vec<Accepted>,
}
```

A `Finding::fatal` cannot be accepted. Say what is wrong, but not the value: the report goes into logs.

## Accepting something

Sometimes there is a reason. Then somebody answers for it, until a day:

```json
{
  "id": "silent-trouble",
  "owner": "kim",
  "reason": "somebody looks at the list every morning until the messages work",
  "until": "2027-03-31"
}
```

After that day, in UTC, the application does not start any more. Look at the report from time to time, not only when it
fails: it has what was accepted, too. An application that runs is not stopped by a day that is over.
