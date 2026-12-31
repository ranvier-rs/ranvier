---
title: Using the CLI
description: Act on executions, let an AI assistant propose actions, compare workflow definitions, and start a new project with the ranvier command
---

```sh
cargo install ranvier-cli --locked
```

This installs the `ranvier` command. It never connects to your database: it calls your service's
[operations API](/guides/operators/) with your credential.

## Connecting

```sh
export RANVIER_INSPECTOR_URL=https://ops.example.com
export RANVIER_INSPECTOR_TOKEN=…
ranvier ops whoami
```

```text
you      kim
sees     all tenants
roles    operator
server   ranvier-inspector 0.61.0
```

The token is never a command-line argument, because every user on a computer can see those (with `ps`, for example). You
can also put it in a file and pass `--token-file`. The token is sent only to that server: redirects are not followed, and
nothing is sent over plain `http://` to another computer. An SSH tunnel to `localhost` is safe; use `--unencrypted` only
on a network where nobody else can listen.

## Inspecting and acting on executions

```sh
ranvier ops list --state held
```

```text
ID        WORKFLOW  STATE  STEP  CHANGED                   REASON
refund-1  refund    held   pay   2027-01-12T17:57:58.755Z  the bank did not answer
```

`show` prints what is known about an execution, and the actions you can take as commands to copy and paste:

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

Use that idempotency key to ask the bank what happened to the payment. Then fill in the reason for your decision, and the
value the step would have returned. The value is JSON, so a string needs its own double quotes inside the shell quotes:

```sh
ranvier ops happened refund-1 pay --revision 3 --reason 'the bank has it' --value '"p-7"'
```

```text
Nothing has happened yet: another person has to approve it with
  ranvier ops approve refund-1 --revision 4
```

Lee inspects it with `show` and approves it. If the execution has changed since you inspected it, nothing happens, and
the output shows the current revision.

| Commands | Purpose |
|---|---|
| `list`, `show`, `history`, `definition` | Inspect executions |
| `happened`, `did-not-happen`, `run-again`, `close`, `restart`, `approve`, `reject` | [Decide](/guides/stopped/) about one execution |
| `cancel`, `pause`, `resume` | Ask the runner that has the execution to cancel, pause, or resume it |
| `store`, `mode` | Whether the store accepts new work, [for all processes](/guides/changing/#stopping-new-work) |
| `schedules`, `hold-schedule`, `release-schedule`, `delete-schedule` | [Schedules](/guides/schedules/) |
| `runners`, `plans`, `check` | The runners, their definitions, and the executions they cannot continue |
| `audit`, `audit-check` | [What operators did](/guides/audit/) |

## In a script

With `--json`, the output is the server's response as it is, and an error is its `Problem`. The exit code tells you the
result:

| Exit code | Meaning |
|---|---|
| 0 | Success. An action that waits for approval also exits with 0: check `outcome` |
| 1 | The answer is no: the server refused, `check` found an execution that cannot continue, `audit-check` found an entry that was changed, or `schematic diff` found a change |
| 2 | Invalid command or arguments |
| 3 | No usable response: the server could not be reached, did not respond in time, or failed. If you were changing something, check whether the change was made before you try again |

## AI assistants (MCP)

`ranvier ops mcp` offers the same operations over the [Model Context Protocol](https://modelcontextprotocol.io), so that
an AI assistant can find out why an execution has stopped:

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

The assistant can read everything its credential can see. It can propose an action, with a reason, and withdraw that
proposal; it has no tool for approving, and the server would refuse anyway. Give it its own credential with
`"agent": true`. `ranvier ops mcp` refuses to start with a person's credential, because everything the tool did would
then count as that person's decision. Without the role `operator`, it can only read.

Beware of prompt injection: some of what the assistant reads was written by others. A step's failure reason may quote a
response from another service, and an ID may come from a customer. The assistant is told not to follow instructions in
that data, but the approval is what you can rely on. Review its proposals as you would a proposal from a stranger.

## Comparing workflow definitions

Your application's binary can [print its workflow definitions](/guides/changing/#checking-before-a-deployment). In a code
review, the definitions show what the code alone does not make obvious:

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

If a definition has changed but its version has not, `schematic diff` says so, because executions that are past the
change cannot continue. The new build's `check` finds those executions in the database. `ranvier schematic show
new.json` prints the steps of all workflows.

## A new project

```sh
ranvier new my-shop
cd my-shop
cargo run
```

This creates the order workflow from [Getting started](/start/), with an in-memory store, so no database is needed.
`--template hello` creates an HTTP API without a workflow. The templates are examples from this repository, matching the
version of the command: they are built and tested with every change, and creating a project needs no network.
