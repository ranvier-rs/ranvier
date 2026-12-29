---
title: Deciding over HTTP
description: Give operators and their tools an API of their own for the executions
sidebar:
  order: 12
---

What people see of an execution that [has stopped](/guides/stopped/), and what they decide, is there over HTTP too.
`ranvier-inspector` puts it on a port of its own, in the process of your service:

```rust title="examples/operate/src/service.rs" items="parts serve"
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

/// The operators have a port of their own, and see how the service ends. What they do is
/// written down, and sealed also after that.
pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config, audit: Log) -> Result {
    let telemetry = telemetry()?;
    telemetry.watch(client);
    let operators = std::fs::read_to_string(std::env::var("OPERATORS")?)?;
    let (runner, inspector) = parts(client, config, Credentials::read(&operators)?)?;
    let numbers = telemetry.clone();
    let inspector = inspector
        .audited(audit.clone())
        .metrics(move || numbers.prometheus());
    let operations = Server::bind(([127, 0, 0, 1], 9090), inspector)?;
    client.start(&refund(), "refund-1", &30).await?;

    let (serves, ends) = oneshot::channel::<()>();
    let seals = tokio::spawn(audit.run(async { _ = ends.await }));
    let service = Service::new().runner(runner).last(operations);
    let ended = service.run(terminated()).await;
    drop(serves);
    seals.await?;
    telemetry.shutdown().await?;
    Ok(ended?)
}
```

It belongs to operators: do not let the port be reached from outside. It is the `last` server of the
[`Service`](/guides/running/), so that they still see how the runners finish what they are doing. If the way to it is
not safe, give the server a certificate with `.tls(…)`: whoever hears a request has the token that comes with it.

## Who may use it

Nothing works without a credential, not on your own computer either. Any page in your browser can reach that port, and
an API that writes "it did not happen" into a journal must not take that from a page. The credentials are a list that
your application reads from wherever it keeps its secrets:

```json
[
  { "token": "…", "subject": "kim", "tenant": "acme", "roles": ["operator"] },
  { "token": "…", "subject": "lee", "all_tenants": true, "roles": ["operator"] },
  { "token": "…", "subject": "nightly-report", "all_tenants": true, "agent": true }
]
```

- A token has at least 32 characters. Make it with `openssl rand -hex 32`. The server keeps only a hash of it.
- Each person has their own. The journal says who has decided something, and two people have to agree to some things: a
  token that several people have makes both worthless. While you replace a token, a person can have two.
- `tenant` lets them see the executions of that tenant only. Without it, `all_tenants` has to say that this is meant.
- Everybody in the list can look. With the role `operator` they can also change something.
- An `agent` is an automated tool. With the role `operator` it can propose an action, and a person approves it.

The list is read when the service starts. If something is wrong with it, the service does not start.

## Looking and deciding

In a terminal there is [`ranvier ops`](/guides/terminal/) for all of this, and in a browser [Studio](/guides/studio/). What
they do is here, for a client of your own.

```sh
curl localhost:9090/v1/executions?state=held -H "authorization: Bearer $KIM"
curl localhost:9090/v1/executions/refund-1 -H "authorization: Bearer $KIM"
```

The second answer has the steps, what a person can do now (`offers`) and what follows from it, and the `revision`. An
action names that revision, so that nobody decides about something else than what they have seen:

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $KIM" \
    -H 'content-type: application/json' -d '{"revision": 3, "reason": "the bank has it",
    "action": {"kind": "happened", "step": "pay", "value": "p-7"}}'
```

```json
{ "outcome": "proposed", "revision": 4 }
```

It could leave a payment behind that nobody knows of, so another person has to agree. Lee looks at the execution, sees
the proposal with its value, and approves revision 4:

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $LEE" \
    -H 'content-type: application/json' -d '{"revision": 4, "action": {"kind": "approve"}}'
```

| `kind` | with | |
|---|---|---|
| `happened` | `step`, `value` | The step, or its undo, has happened |
| `did_not_happen`, `run_again` | `step` | It has not, or it is to be tried again |
| `close` | | The execution ends as it is |
| `restart` | `new_id` | Another one begins with the same input |
| `approve`, `reject` | | About what was proposed |

An answer that is no success is a `Problem`. A 409 of the `type` `/problems/stale` says that the execution has changed:
look again. A 503 of the `type` `/problems/busy` says that the same request may work later.

No answer has values from the journal, except the one of a proposal, and only operators see that. The reasons that steps
give are there for everybody in the list: do not write anything into a `Failure` that they should not know.

## Everything else

| | |
|---|---|
| `GET /` | The versions of the API, and who the server takes you for |
| `GET /v1/executions` | `workflow`, `state`, `tenant`, `parent`, `unfinished`, `unchanged_for` (seconds) |
| `GET /v1/executions/{id}`, `…/history`, `…/definition` | Where it stands, what has happened, its steps |
| `POST /v1/executions/{id}/cancel`, `…/pause`, `…/resume` | |
| `GET /v1/store`, `PUT /v1/store/mode` | What the store takes, [for all processes](/guides/changing/) |
| `GET /v1/schedules`, `POST …/{name}/hold`, `…/release`, `DELETE …/{name}` | [Schedules](/guides/schedules/) |
| `GET /v1/runners`, `/v1/plans` | The runners that are alive, and their definitions |
| `GET /v1/check` | The executions that this process cannot go on with |
| `GET /v1/audit`, `/v1/audit/check` | [What people did](/guides/audit/), and whether that is as it was written. For operators |
| `GET /metrics` | [The metrics](/guides/watching/#prometheus), if the application gives them, for whoever sees all tenants |
| `GET /healthz` | Whether this server answers, for everybody |

The [OpenAPI document](https://github.com/ranvier-rs/ranvier/blob/next/crates/ranvier-inspector/openapi/v1.json) has all
of it, to make a client from. Within `/v1` something may be added, and nothing changes its meaning: let your client
ignore what it does not know.

What people change here can go into a [log that nobody can change](/guides/audit/), with those who have tried and may not.

## Acting for people

An application that your operators log in to, such as [Studio](/guides/studio/), has one credential, and says with each request whom it acts for:

```json
{ "token": "…", "subject": "desk", "all_tenants": true,
  "acts_for": { "tenants": ["acme"], "roles": ["operator"] } }
```

```sh
curl localhost:9090/v1/executions -H "authorization: Bearer $DESK" \
    -H 'ranvier-for: kim' -H 'ranvier-for-tenant: acme' -H 'ranvier-for-roles: operator'
```

The person is then the one who has decided, and the journal has the credential next to them, as `via`. Names are
percent-encoded. `*` is all tenants, if `acts_for` says `all_tenants`. If the application forgets the tenant, that is an
error.

[As always](/guides/people/#approving), whoever comes this way can propose and not approve. `"approvals": true` turns that
on, and then only the login of that application makes sure that two people have agreed. `startup::check` says so, and
somebody has to [accept](/guides/production/) it.
