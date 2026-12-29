# Streams

One step of a workflow can hand out items, one after the other, to a consumer in the same process.
Its only effect is to hand them out. The items are not in the journal.

| Rule | |
|---|---|
| STR-001 | The consumer gets the items as they are, in the order they were sent. It sees their end only when the result of the stream step or the end of the execution is in the journal, or when the execution goes on without it: another runner has taken it over, or a person is waited for (STR-005). |
| STR-002 | A stream is opened once: opening it again with the same input says so, and another input is an error. |
| STR-003 | When the consumer is gone, the execution is cancelled and the steps before the stream are undone. Before the stream step this is written at once. The stream step is told, and if it ends with a result all the same, the execution goes on. |
| STR-004 | A consumer lives no longer than its process. If the process ends before the stream step has a result, the step goes on until the grace is over, and what is before it is cancelled at once. If the process dies, another runner cancels the execution and undoes its steps. |
| STR-005 | As long as there is a consumer, the execution belongs to the runner of its process, even while it waits for the next attempt of a step. If a step before the stream waits for a person, the consumer sees the end and the execution is cancelled; what the person decides comes first. |
| STR-006 | The time limit of a stream counts from the beginning of the step to its end. The limit for the next item counts from the beginning or from the last item that was handed over, and stands still while the step waits for the consumer. If a limit and an item come at the same time, the limit counts. Either one is a failure with its own cause, and what is before the stream is undone. |
| STR-007 | A stream step is not tried again. A refusal is a failure, and so are, as faults, a panic, an effect that nobody knows of, and a result that cannot be written. |
| STR-008 | A position is written when the consumer has taken every item sent before it, even if the consumer is gone by then. Every position is one write. The undo of an earlier step and the steps after the stream see the last one, in whatever process they run. A position that cannot be written is a fault. |
| STR-009 | At most as many items as the buffer has room for wait for the consumer, 64 if nothing else is said. If there are more, the step waits. |
| STR-010 | A step of the application that keeps the way for items after it has ended does not keep the consumer waiting. |
| STR-011 | As soon as the stream step has a result, the consumer sees the end of the items, and the execution goes on without it: the steps after the stream can be taken over and paused like any others. If one of them is refused, what is before the stream is undone. |
