---
title: Who may do what
description: Say who starts, asks and decides, keep tenants apart, and act for people
sidebar:
  order: 7
---

Ranvier does not log anybody in. Your application does ([over HTTP](/guides/signing-in/), for example), and says who it
is with a `Caller`. Everything that is
done through `client.by(caller)` is then done by them, and the journal says so.

A `Caller` has a name, which has to be the same wherever the person comes from. It can have a tenant, roles and
other claims, and it can be an automated tool (`agent`). What is in it is written to the journal: never put a
token there.

The example changes a salary, for several companies:

```sh
head -c 32 /dev/urandom > payroll.key
PAYROLL_KEY=payroll.key cargo run -p example-payroll
```

## Who may start it

A workflow can say itself who may start it, and with what:

```rust title="examples/payroll/src/main.rs" items="change_salary"
/// It does not matter where the start comes from: this is asked every time.
fn change_salary() -> Workflow<Payroll, Change, Option<u32>> {
    let flow = Flow::new("change-salary").step("change", change);
    flow.build().allow(|caller, change| {
        caller.roles.iter().any(|role| role == "hr") && caller.subject != change.employee
    })
}
```

This is asked wherever a client starts it: for a page, in a batch, in a tool, and for `client.restart`. If the answer
is no, `StartError::Forbidden` comes back and nothing is written. It is not asked

- for a workflow that another one starts as its step: whoever may start that one has the whole of it,
- for a [schedule](/guides/schedules/): nobody asks then, and the definition is yours,
- for [`Action::Restart`](/guides/stopped/): whoever you let act on executions may do each of them again.

## Tenants

A caller with a tenant starts executions in that tenant, and finds no others: they get the same answer as if there
were none. Only the ids belong to all of them together: a start says `IdTaken` if another tenant has the id. So do not
take an id from a tenant as it is, and put the tenant in front of it.

A caller without a tenant finds all of them. That is right for an operator, and wrong for a program that forgot to say
it. With `tenant_required()` such a call is an error, unless it says `across_tenants()`:

```rust title="examples/payroll/src/main.rs" items="store clean_up"
/// Only what has the key can read an amount. And who forgets to say for which
/// company they ask gets an error, not all of them.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}

/// Deletes what ended long ago, as it is done once a day.
async fn clean_up(client: &Client<MemoryStore>) -> Result<u64> {
    let year = Duration::from_secs(365 * 24 * 60 * 60);
    let everywhere = client.by(Caller::new("clean-up")).across_tenants();
    Ok(everywhere.purge("change-salary", year).await?)
}
```

Have this in every process that opens the store. Tenants are told apart by Ranvier and not by the database: whoever
can read the tables sees them all.

## Acting for a person

Usually a person does not come with a credential of their own. A web application has one, and says for whom it
acts. `acting_for` makes a `Caller` from both:

```rust title="examples/payroll/src/main.rs" items="person"
/// The person in front of the web application, which has a credential of its
/// own. What it may do is in its configuration. Everything else comes with the
/// request, and gets no further than that.
fn person(name: &str, company: &str, roles: &[String]) -> Result<Caller> {
    let scope = Delegation::in_tenants(["red", "blue"]).roles(["hr"]);
    let desk = Caller::new("web-desk");
    Ok(desk.acting_for(&scope, name, Some(company), roles)?)
}
```

- `Delegation` is what the credential may do: for which tenants, and which roles a request can ask for. Keep it with
  the credential. It must never come with the request.
- A role outside of it is left out. A tenant outside of it is an error.
- The journal has both names: that of the person, and `via` the credential.
- A credential of a tenant never gets out of it, and a tool that acts for a person is still a tool: it proposes, and
  does not approve.

### Approving

A [decision](/guides/stopped/#deciding) that could do harm needs a second person. Somebody for whom a credential
acts cannot be that person, unless its `Delegation` says `.approvals()`.

**The moment you turn that on, what protects the approval by two people is the login of the other side.** Its
credential can name any two people. Turn it on only for an application that logs each of them in, and that nobody
can use without that.
