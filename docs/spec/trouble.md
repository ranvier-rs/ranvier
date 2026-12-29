# Telling of trouble

| Rule | |
|---|---|
| TRO-001 | When an execution fails, or a step begins to wait for a person, the workflow for trouble is started once, with the execution, its state, the step and the reason, in its tenant and by `ranvier:trouble`. If there was more trouble before anybody told of it, that happens once for all. |
| TRO-002 | That does not get lost and does not happen twice, whenever a runner dies or a write gets no answer. If no runner has such a workflow, it happens when one has, unless the execution was deleted before. |
| TRO-003 | Nobody is told of what happened before the store has seen that workflow for the first time, whatever is written to that execution later. |
| TRO-004 | Nobody is told of the trouble of such an execution itself, or of one that its steps wait for. |
| TRO-005 | A store that takes nothing new tells of the trouble of what is there. |
| TRO-006 | An execution that is tried again every minute and still waits for the same reason is told of once. |
