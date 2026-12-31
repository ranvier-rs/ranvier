---
title: Operations API
description: Give operators and their tools a separate HTTP API for inspecting and acting on executions
---

Everything operators can see and decide about an execution that [has stopped](/guides/stopped/) is also available over
HTTP. `ranvier-inspector` serves this API on a separate port, inside your service's process:

```rust title="examples/operate/src/service.rs" items="parts serve"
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

/// The operators have a port of their own, and can watch the service shut down. What they do
/// is recorded, and is still sealed after that.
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

The port is for operators only: do not expose it outside your network. Register the server as the `last` one in the
[`Service`](/guides/running/), so that operators can still watch the runners finish their work during shutdown. If the
network path to it is not trusted, give the server a certificate with `.tls(…)`: anyone who can read a request also gets
the token in it.

## Authentication and permissions

Every request needs a credential, even on your own computer. Any web page open in your browser can send requests to
that port, and an API that records "it did not happen" in a journal must not accept that from a web page. The credentials
are a list that your application loads from wherever it keeps its secrets:

```json
[
  { "token": "…", "subject": "kim", "tenant": "acme", "roles": ["operator"] },
  { "token": "…", "subject": "lee", "all_tenants": true, "roles": ["operator"] },
  { "token": "…", "subject": "nightly-report", "all_tenants": true, "agent": true }
]
```

- A token has at least 32 characters. Generate one with `openssl rand -hex 32`. The server keeps only a hash of it.
- Give each person their own token. The journal records who made each decision, and some decisions need two people to
  agree. A token shared by several people defeats both. While you rotate a token, a person can have two.
- With `tenant`, a credential sees only that tenant's executions. Without it, you must set `all_tenants` to show that
  access to every tenant is intended.
- Every credential in the list can read. With the role `operator`, it can also make changes.
- An `agent` is an automated tool. With the role `operator`, it can propose an action, and a person approves it.

The list is loaded when the service starts. If anything in it is invalid, the service does not start.

## Inspecting and acting on executions

In a terminal, [`ranvier ops`](/guides/terminal/) does all of this, and in a browser, [Studio](/guides/studio/) does.
This section shows the HTTP requests behind them, in case you build your own client.

```sh
curl localhost:9090/v1/executions?state=held -H "authorization: Bearer $KIM"
curl localhost:9090/v1/executions/refund-1 -H "authorization: Bearer $KIM"
```

The second response contains the steps, the actions an operator can take now (`offers`) along with what each one would
lead to, and the `revision`. An action includes that revision, so that nobody acts on a state other than the one they
have seen:

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $KIM" \
    -H 'content-type: application/json' -d '{"revision": 3, "reason": "the bank has it",
    "action": {"kind": "happened", "step": "pay", "value": "p-7"}}'
```

```json
{ "outcome": "proposed", "revision": 4 }
```

This decision could leave behind a payment that nobody tracks, so a second person has to approve it. Lee inspects the
execution, reviews the proposal and its value, and approves revision 4:

```sh
curl localhost:9090/v1/executions/refund-1/actions -H "authorization: Bearer $LEE" \
    -H 'content-type: application/json' -d '{"revision": 4, "action": {"kind": "approve"}}'
```

| `kind` | Fields | Meaning |
|---|---|---|
| `happened` | `step`, `value` | The step, or its undo, did happen |
| `did_not_happen`, `run_again` | `step` | It did not happen, or it should be tried again |
| `close` | none | End the execution as it is |
| `restart` | `new_id` | Start a new execution with the same input |
| `approve`, `reject` | none | Approve or reject the pending proposal |

Every error response is a `Problem`. A 409 with the `type` `/problems/stale` means that the execution has changed since
you read it: read it again. A 503 with the `type` `/problems/busy` means that the same request may succeed later.

No response contains values from the journal, except the value of a pending proposal, and only operators see that one.
The failure reasons that steps return are visible to every credential in the list: do not put anything into a `Failure`
that they should not know.

## Other endpoints

| Endpoint | Description |
|---|---|
| `GET /` | The API versions, and who the server takes you for |
| `GET /v1/executions` | List executions, filtered by `workflow`, `state`, `tenant`, `parent`, `unfinished`, `unchanged_for` (seconds) |
| `GET /v1/executions/{id}`, `…/history`, `…/definition` | Where the execution stands, what has happened, and its steps |
| `POST /v1/executions/{id}/cancel`, `…/pause`, `…/resume` | Ask the runner that has the execution to cancel, pause, or resume it |
| `GET /v1/store`, `PUT /v1/store/mode` | Whether the store accepts new work, [for all processes](/guides/changing/#stopping-new-work) |
| `GET /v1/schedules`, `POST …/{name}/hold`, `…/release`, `DELETE …/{name}` | [Schedules](/guides/schedules/) |
| `GET /v1/runners`, `/v1/plans` | The runners that are alive, and their definitions |
| `GET /v1/check` | The executions that this process cannot continue. For operators of all tenants |
| `GET /v1/audit`, `/v1/audit/check` | [What operators did](/guides/audit/), and whether that record is unchanged. For operators |
| `GET /metrics` | [Metrics](/guides/watching/#prometheus), if the application provides them. For credentials with access to all tenants |
| `GET /healthz` | Whether this server responds. No credential needed |

The [OpenAPI document](https://github.com/ranvier-rs/ranvier/blob/main/crates/ranvier-inspector/openapi/v1.json) describes
all of it, so you can generate a client from it. Within `/v1`, things may be added, but nothing changes its meaning: make
your client ignore fields it does not know.

Changes made through this API can be recorded in a [tamper-evident audit log](/guides/audit/), including attempts by
people who were not allowed to make them.

## Acting for people

An application that your operators sign in to, such as [Studio](/guides/studio/), has a single credential and states in
each request whom it acts for:

```json
{ "token": "…", "subject": "desk", "all_tenants": true,
  "acts_for": { "tenants": ["acme"], "roles": ["operator"] } }
```

```sh
curl localhost:9090/v1/executions -H "authorization: Bearer $DESK" \
    -H 'ranvier-for: kim' -H 'ranvier-for-tenant: acme' -H 'ranvier-for-roles: operator'
```

The person named in `ranvier-for` is then the one who made the decision, and the journal records the application's
credential next to them, as `via`. Names in these headers are percent-encoded. `*` means all tenants, which is allowed
only if `acts_for` includes `all_tenants`. A request without the tenant is an error.

[As always](/guides/people/#approving), someone who acts through such a credential can propose but not approve.
`"approvals": true` allows approving too, and then only that application's login ensures that two different people
agreed. `startup::check` reports this, and someone has to [accept](/guides/production/) it.
