# Steps, undoing, lanes

What an execution does next follows from its definition and its journal alone.

| A step is | Its effect | If its answer is lost |
|---|---|---|
| once (the default) | Outside, and must not happen twice | A person decides |
| repeatable | Outside, and may happen again, even at the same time | It is done again |
| a transaction | SQL, committed together with the journal | It was rolled back: it is done again |
| a repeated transaction | The same, round after round | It goes on from the last round |
| a stream | Hands out items | The execution is cancelled |
| a signal, a time, another execution | None of its own | [It goes on waiting](waiting.md) |

## Steps

| Rule | |
|---|---|
| STP-001 | In every state an execution can reach: no effect that may have happened is repeated or undone by itself; no accident undoes anything; a step is passed only by success or by a decision; nothing goes on after undoing began; what was done last is undone first; no lane stands because of another; nothing is left undone or unknown at an end; and there is always a way to an end. |
| STP-002 | A step that is done once waits for a person if it does not know its answer, panics, or runs out of time. It is not repeated, however many attempts it has. |
| STP-003 | A step that may be repeated, or that is a transaction, is tried again after an accident. When its attempts are used up it waits for a person: that is not a refusal. |
| STP-004 | After a final refusal the step that is done instead has its turn, with attempts of its own; after that, what was done before is undone and the execution fails. |
| STP-005 | A temporary refusal is tried again until the attempts are used up, and is a refusal then. |
| STP-006 | A step that stops because it was asked to has used no attempt. If nobody asked, it was a temporary refusal. |
| STP-007 | A lost runner uses no attempt, and neither does a lost connection of a transaction. A step whose runner was lost three times without progress waits for a person, whatever its attempts did in between. |
| STP-008 | A committed round of a repeated transaction gives the step all its attempts back. After it, a refusal waits for a person. |
| STP-009 | With `hold_on_refusal` a final refusal waits for a person instead of undoing. If the person says that it did not happen, the execution undoes. |
| STP-010 | All attempts of a step have the same idempotency key. Its undo, other steps and other executions have other keys, also a step of a new version that has the name another one had. |
| STP-011 | The answer of a runner that was taken for dead counts if the step still waits because of that. An answer of the step that was refused is none of the step that is done instead. Otherwise it is noted and changes nothing. |
| STP-012 | A person can say that a step happened only if nobody knows; that it did not happen only if no round of it was committed; and nothing about a step that does not wait. |
| STP-013 | The result of a step is read back before it counts. One that cannot be written or read is an accident. |
| STP-014 | A step knows the id, the input and the caller of its execution, the number of its attempt, and its idempotency key. |
| STP-015 | The reason a step gives is cut after 4,096 bytes. |
| POL-001 | The pause between attempts doubles up to the longest one. |
| POL-002 | A step or an undo that says after how long it is worth another try is tried again after that time and not after the pause of its policy, which still says how often. |

## Undoing, cancelling, pausing

| Rule | |
|---|---|
| UND-001 | Steps are undone from the last one that succeeded to the first. A step without an undo is passed over. |
| UND-002 | An undo that does not work does not stop the others. When all have been tried, the execution waits for a person. |
| UND-003 | An undo whose answer is lost waits for a person, unless it may be repeated. |
| UND-004 | An undo is treated as what it began as, even if a later definition says that it may be repeated. |
| UND-005 | A person can say that an undo happened, that the step stays as it is, or that it is to run again. |
| CAN-001 | If every step has succeeded, the execution completes, even if it was cancelled during the last one. |
| CAN-002 | A cancelled execution first finds out what happened: it does not undo beside a step that nobody knows about, a transaction that a step ended itself among them. |
| CAN-003 | What was written first is the cause of the end: a refusal after the cancellation does not make it failed, nor the other way round. |
| CAN-004 | A step that waits for a signal or a time stops at once. A child is told once to cancel, and its end is waited for. |
| CAN-005 | A repeated transaction that is done in part is left as it is, if nothing before it is to be undone. Otherwise a person decides whether it is finished first. |
| CAN-006 | A stream that loses its runner or its consumer before it has a result cancels its execution. The steps after it are like any other. |
| PAU-001 | A paused execution begins no step, no undo and no choice. Answers are still written. Cancelling ends the pause. |
| PAU-002 | An execution can be closed when nothing in it moves and a person is waited for. No function does it yet. |

## Lanes

| Rule | |
|---|---|
| LAN-001 | Lanes that run together each go on by themselves. The next step begins when all are finished, with their results in the order of the definition. |
| LAN-002 | The refusal of an optional lane undoes that lane, and the next step gets it as an `Err`. |
| LAN-003 | The refusal of any other lane lets the others finish the step they are at, and undoes what all of them did. |
| LAN-004 | `each` has one lane for every item of the list in the journal, at most 1,000. If the value is no list or too long, a person is waited for. |
| LAN-005 | A choice is written down and not made again. |
| LAN-006 | At most so many attempts as `each` says are under way in its lanes, those of undos and executions of their own included. Lanes that wait for a person, a signal or a time are not counted. |

## A new definition

| Rule | |
|---|---|
| ADP-001 | An execution goes on with another definition if the steps that are done have the same names, still have or still lack an undo, and lanes that began are the same lanes. |
| ADP-002 | A step that is under way, unknown or done in part, and an undo that has begun, must have the same kind. |
| ADP-003 | What has not begun may be anything, and so may a step that was refused for good: it stays refused, even if it is gone. To a lane that is finished nothing can be added. |
