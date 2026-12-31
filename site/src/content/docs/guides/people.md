---
title: Permissions and tenants
description: Control who can start, query and approve executions, keep tenants apart, and act on behalf of users
---

Ranvier does not authenticate anyone. Your application does that ([over HTTP](/guides/signing-in/), for example) and
tells Ranvier who the user is with a `Caller`. Everything done through `client.by(caller)` is then done as that caller,
and the journal records it under their name.

A `Caller` has a name (`subject`), which must be the same for one user however they connect. It can also have a tenant,
roles and other claims, and it can mark an automated tool (`agent`). Everything in a `Caller` is written to the journal
in plain text, so never put a token in it.

The example changes salaries in several companies:

```sh
head -c 32 /dev/urandom > payroll.key
PAYROLL_KEY=payroll.key cargo run -p example-payroll
```

## Who can start a workflow

A workflow can decide for itself who can start it, and with which input:

```rust title="examples/payroll/src/main.rs" items="change_salary"
/// This check runs on every start, no matter where it comes from.
fn change_salary() -> Workflow<Payroll, Change, Option<u32>> {
    let flow = Flow::new("change-salary").step("change", change);
    flow.build().allow(|caller, change| {
        caller.roles.iter().any(|role| role == "hr") && caller.subject != change.employee
    })
}
```

The check runs wherever a client starts the workflow: from a web page, in a batch job, in a tool, and in
`client.restart`. If it returns `false`, the start returns `StartError::Forbidden` and nothing is written. The check
does not run:

- for a workflow that another workflow starts as one of its steps: whoever can start the outer workflow can run all
  of it,
- for a [schedule](/guides/schedules/): there is no caller to check, and the schedule is defined in your own code,
- for [`Action::Restart`](/guides/stopped/#restarting-an-execution): anyone you allow to act on executions can restart any of
  them.

## Tenants

A caller with a tenant starts executions in that tenant and cannot see any others: for them, executions of other
tenants do not exist. Only execution IDs are shared by all tenants: a start returns `IdTaken` if another tenant already
uses the ID. So do not use an ID that a tenant gives you as it is. Put the tenant in front of it as a prefix.

A caller without a tenant sees the executions of all tenants. That is right for an operator, and wrong for a program
that forgot to set the tenant. With `tenant_required()`, such a call is an error unless it calls `across_tenants()`:

```rust title="examples/payroll/src/main.rs" items="store clean_up"
/// Only a process with the key can read an amount. A caller that forgets to name
/// the company gets an error, not the data of all companies.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}

/// Deletes executions that ended long ago. Call it once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

Set this in every process that opens the store. Ranvier keeps tenants apart, not the database: anyone who can read
the tables sees the data of all tenants.

## Acting on behalf of a user

Users usually do not have a credential of their own for Ranvier. A web application has one, and tells Ranvier on whose
behalf it acts. `acting_for` builds a `Caller` from both:

```rust title="examples/payroll/src/main.rs" items="person"
/// The person who uses the web application. The application has a credential of its
/// own, and its configuration says what it may do. Everything else comes with the
/// request, and cannot exceed those permissions.
fn person(name: &str, company: &str, roles: &[String]) -> Result<Caller> {
    let scope = Delegation::in_tenants(["red", "blue"]).roles(["hr"]);
    let desk = Caller::new("web-desk");
    Ok(desk.acting_for(&scope, name, Some(company), roles)?)
}
```

- `Delegation` is what the credential is allowed to do: in which tenants it may act, and which roles a request may
  ask for. Keep it with the credential. It must never come from the request.
- A requested role outside the `Delegation` is dropped. A tenant outside it is an error.
- The journal records both names: the user's, and the credential's as `via`.
- A credential that has a tenant never acts outside that tenant. An automated tool that acts for a user is still an
  automated tool: it can propose, but not approve.

### Approving

A [decision](/guides/stopped/#deciding-about-a-held-step) that could repeat or leave behind a side effect (something that happens
outside the journal, such as a payment or an email) needs a second person to approve it. A user for whom a credential
acts cannot be that second person, unless the credential's `Delegation` calls `.approvals()`.

**Once you turn that on, only the application's login makes sure that two different people agreed.** The credential
can name any two users. Turn it on only for an application that signs in every user and that nobody can use without
signing in.
