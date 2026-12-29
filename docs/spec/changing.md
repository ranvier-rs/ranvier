# Changing what runs

A new build, another definition, and a store that is to take nothing new.

## Another version

| Rule | |
|---|---|
| UPG-001 | A runner takes over an execution that began with another definition of the same workflow if no living runner has that definition and its own one was offered later. An execution that nobody takes over waits. After a minute its row says why, if a runner has another definition of its workflow; nothing is written to its journal, and a runner with its definition goes on with it. |
| UPG-002 | An upgrade names a step or a lane by its address in the version before, and what it inserts by that in the version after. `*` stands for every lane of a list. A new name takes the place of the last part of an address. |
| UPG-003 | An execution goes on with another version if there is an upgrade from its own. That one and all that follow are applied, one after another. A definition that names no version has version 1. |
| UPG-004 | The steps that follow, and the undos of those that are done, get the input, the results and the positions of the new version. A choice, and the key that a step has given to others, stay as they are. |
| UPG-005 | A step that was inserted where the execution has been counts as done, with the value the upgrade gives and nothing to undo. One that was removed is as if it had not been, also if nobody knows whether it happened. If it is done or under way and has an undo, if it is done in part, or if it waits for another execution, the execution waits. |
| UPG-006 | What an upgrade changes is written down once, in one record. The records before it stay as they are, and nobody needs the upgrade to read the journal later. |
| UPG-007 | If the function of an upgrade fails or panics, if it gives a value that is too large, if a list has another number of items than lanes, or if the new code cannot read a value it needs, the execution waits as in UPG-001. |
| UPG-008 | The answer of an attempt that began in another version, by a runner that was taken for dead, is only noted. |
| UPG-009 | An upgrade that speaks of a step the definition does not have, two upgrades from one version, and an upgrade of a workflow that is a lane panic while the definition is built. |
| UPG-010 | A check says which executions that have not ended would wait with these definitions, at which step and why. It reads the values the steps would get, writes nothing and does no step. A caller of a tenant hears only of its own. |
| UPG-011 | A definition that is preferred is the latest one of its workflow from then on. This is not for a caller of a tenant or an automated tool. |
| UPG-012 | The binary of an application has the commands `plans`, `check` and `prefer`. `plans` does not open the store. |
| UPG-013 | An execution that was started without a consumer waits if the new version has a stream ahead. If it is cancelled or has failed, it is undone with the new version. |

## While a runner runs

| Rule | |
|---|---|
| RPL-001 | Other retries, time limits or code for the same steps hold for every attempt that begins after they were replaced, also in executions that run. |
| RPL-002 | A definition with other steps replaces the one before only if every execution that has not ended can go on with it. Otherwise nothing changes, and the answer lists the others. |
| RPL-003 | When a definition was replaced, attempts under way end with the old one, nothing more begins with it, and the execution goes on with the new one. If such an attempt leads to where the new one has no place for it, the execution goes on with the old one as long as this runner runs. An execution that is started with the old one goes on with the new one as well. |
| RPL-004 | A stream that was opened ends with its old definition, also if its first item is yet to come. None can be opened with it any more. |
| RPL-005 | The number of executions a runner runs at the same time can be changed while it runs. |
| RPL-006 | A replacement with other steps counts like a deployment: a process that starts again with the definition of before does not take over what has gone on with the new one, except by UPG-011. |

## The mode of a store

| Rule | |
|---|---|
| MOD-001 | A store that is draining or stopped takes no new execution, from no process and in no way to start one, except those that its own steps start. A start that is repeated finds its execution as always. |
| MOD-002 | In a store that is draining, what is there goes on to its end: with the executions its steps wait for, those its steps start, signals, cancellations and decisions. |
| MOD-003 | When a new mode is set, every start that was let in before is in the store. A transaction with a start is waited for; if it does not end, the mode does not change. One that began before and still sees the past is refused by the database. |
| MOD-004 | In a store that is stopped no step and no undo begins, and no choice is made, within five seconds. Answers of attempts under way, requests, signals and decisions are written. When it opens again, everything goes on. |
| MOD-005 | A mode is set with a reason, and the store says who has set it, why and when. It is not for a caller of a tenant, who hears only what the mode is, or an automated tool. |
