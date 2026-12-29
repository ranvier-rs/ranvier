---
title: From a terminal
description: Decide about executions, let an automated tool propose, compare definitions, and begin a new project with the command ranvier
sidebar:
  order: 16
---

```sh
cargo install --git https://github.com/ranvier-rs/ranvier --branch next ranvier-cli
```

This is the command `ranvier`. It has no way into your database: it asks the [operations API](/guides/operators/) of your
service, as you.

## Who you are

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com
export RANVIER_INSPECTOR_TOKEN=…
ranvier ops whoami
```

```text
you      kim
sees     all tenants
roles    operator
server   ranvier-inspector 0.60.0
```

The token is never an argument, because everybody on a computer can see those. It can also be in a file, with
`--token-file`. It goes to that server and to no other one, and not over `http://` to another computer: an SSH tunnel to
`localhost` is safe, and `--unencrypted` is for a network in which nobody else listens.

## Deciding

```sh
ranvier ops list --state held
```

```text
ID        WORKFLOW  STATE  STEP  CHANGED                   REASON
refund-1  refund    held   pay   2027-01-12T17:57:58.755Z  the bank did not answer
```

`show` says what is known, and what you can do as commands to paste:

```sh
ranvier ops show refund-1
```

```text
refund-1: refund is held at pay
  the bank did not answer
  started 2027-01-12T17:57:58.719Z by shop, changed 2027-01-12T17:57:58.755Z, revision 3

STEP  STATE        REASON
pay   unknown      the bank did not answer
tell  not_started

What you can do:
  ranvier ops happened refund-1 pay --revision 3 --reason '' --value ''
      ask with the key 9c30e3aba6f51dedb89f2999133d8663
      then it is ready at tell
      another person has to approve it
  ranvier ops did-not-happen refund-1 pay --revision 3 --reason ''
  …
```

Ask the bank with that key what has become of the payment. Then fill in why you decide so, and what the step would have
answered. That is JSON, so a text has quotes of its own:

```sh
ranvier ops happened refund-1 pay --revision 3 --reason 'the bank has it' --value '"p-7"'
```

```text
Nothing has happened yet: another person has to approve it with
  ranvier ops approve refund-1 --revision 4
```

Lee looks at it with `show`, and approves it. If the execution has changed since you looked at it, nothing happens, and
you hear which revision it has now.

| | |
|---|---|
| `list`, `show`, `history`, `definition` | Executions |
| `happened`, `did-not-happen`, `run-again`, `close`, `restart`, `approve`, `reject` | [Decisions](/guides/stopped/) about one |
| `cancel`, `pause`, `resume` | Requests to the runner that has it |
| `store`, `mode` | What the store takes, [for all processes](/guides/changing/) |
| `schedules`, `hold-schedule`, `release-schedule`, `delete-schedule` | [Schedules](/guides/schedules/) |
| `runners`, `plans`, `check` | Who does the work, with which definitions, and what they cannot go on with |
| `audit`, `audit-check` | [What people did](/guides/audit/) |

## In a script

With `--json` the output is the answer of the server, and an error is its `Problem`. What the command ends with says what
came of it:

| | |
|---|---|
| 0 | All is well. Something that waits for approval is so too: look at `outcome` |
| 1 | The answer is no: the server refuses, `check` has found an execution that cannot go on, `audit-check` an entry that is not as it was, or `schematic diff` a change |
| 2 | It cannot be asked like this |
| 3 | Nobody could answer. After a change, look whether it was made before you do it again |

## An automated tool

`ranvier ops mcp` serves the same over the [Model Context Protocol](https://modelcontextprotocol.io), for an assistant
that is to find out why something has stopped:

```json
{
  "mcpServers": {
    "ranvier": {
      "command": "ranvier",
      "args": ["ops", "mcp", "--url", "https://ops.example.com", "--token-file", "/run/secrets/helper"]
    }
  }
}
```

It can look at everything the credential sees. It can propose an action, with a reason, and take that back; it has nothing
to approve with, and the server would refuse it. Give it a credential of its own with `"agent": true`. With that of a
person it does not begin: whatever the tool did then would be the decision of that person. Without the role `operator` it
can only look.

What an assistant reads there was partly written by others: the reason of a step may quote an answer of another service,
and an id may come from a customer. It is told not to follow what stands there. The approval is what you can rely on, so
look at what it proposes as you would at the proposal of somebody you do not know.

## What has changed in a definition

The binary of an application [writes its definitions](/guides/changing/#checking-before-a-deployment). In a review they
say what the code alone does not show at once:

```sh
ranvier ops plans --json > running.json
./my-service plans > new.json
ranvier schematic diff running.json new.json
```

```text
trip 1 -> 2
  - book     undo once
  - fax
  + reserve  undo once
  + insure   undo once
    paid     signal
    ticket
```

If a definition has changed and still has the same version, it says so: executions that are past the change cannot go on
then. Which ones these are, `check` of the new build finds in the database. `ranvier schematic show new.json` has the
steps of all workflows.

## A new project

```sh
ranvier new my-shop
cd my-shop
cargo run
```

It begins with the order of [Getting started](/start/), without a database. `--template hello` is an API over HTTP without
a workflow. The templates are examples of this repository, in the version of the command: they are built and tested with
each change, and it needs no network to write them.
