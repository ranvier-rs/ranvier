# Waiting for a signal, a time, another execution

A step can wait for something that is not its own effect. Nothing about it can be lost, and no runner is
needed meanwhile.

| Rule | |
|---|---|
| WAI-001 | The first answer to a signal counts, with the caller who sent it. It may come before the execution waits for it. To send the same value again is no error and changes nothing, whoever does it; another value is an error. |
| WAI-002 | If no answer is in the journal when the time is over, the next step gets `None`: that is no refusal. An answer that is there counts, even if it came later than that. Nothing is taken for a step that is passed, a way that was not chosen, or an execution that is over or is to stop. |
| WAI-003 | A signal can say who may answer what. Whoever may not learns neither whether nor what was answered. The definition says that there is such a rule, so that a signal of the same name without one is refused as well. |
| WAI-004 | If several lanes wait for the same signal, whoever answers says which lane is meant. That can be a lane of a list that is not there yet. |
| WAI-005 | The end of a time is written down when it begins. It goes on without a runner and while the execution is paused, and a cancellation does not wait for it. |
| WAI-006 | A child is an execution of its own, with the value so far and the caller of its parent. Any runner that has its workflow runs it. Its result is that of the step. If it failed or was cancelled, the step is refused. If a person closed it, the step waits for a person, and to run it again starts another one. |
| WAI-007 | That a step waits for a child and the start of the child are one write, and so are the end of the child and the call to its parent. Nobody has to look whether a child has ended. |
| WAI-008 | If the parent is to stop, its child is told once to cancel, by the same person, and its end is waited for before anything is undone. If it succeeds all the same, the undo of the step has its turn. To pause one of them does not pause the other. |
