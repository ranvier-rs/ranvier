# What people decide

| Rule | |
|---|---|
| OPS-001 | A decision names the revision of the execution it was made on. If anything has been written since, it is refused with the revision there is now. |
| OPS-002 | A decision that could repeat an effect or leave one behind is proposed by one person and applied when another one approves that revision. Until then nothing changes. To run a step or an undo again that may happen twice, or that was rolled back, needs no approval. |
| OPS-003 | Whoever proposes does not approve, with whatever credential they come, and neither does who acts for them. Two people whose requests come through the same credential, such as that of a web application, are two people. An automated tool only proposes, whatever it is. |
| OPS-004 | A proposal is void as soon as anything else is written. |
| OPS-005 | The explanation of an execution says where it stands, what a person can do about it or about which step, whether that needs approval, the idempotency key the step or its undo has given away, what is proposed, with its value, and which steps wait for which signal, time or execution. |
| OPS-006 | A decision has a reason. One that does not fit how the step stands, or whose value is too large, is refused, and nothing is written. |
| OPS-007 | An execution cannot be paused as long as it needs the consumer of its stream. |
| OPS-008 | Somebody for whom a credential acts can approve only if the scope of the credential says so. That is not in the journal. |
| OPS-009 | Executions that ended long enough ago can be deleted, by workflow and by nobody but a person, together with those their steps have waited for. If one of these has not ended or has an answer that came too late, all of them stay, and so does one whose parent is there. The id can be used again. |
| OPS-010 | An execution that waits for a person, and in which nothing goes on without one, can be ended as it is, if another person approves. Nothing is undone. That needs neither its definition nor its values. For a step that waits for this execution nobody knows whether it happened. |
| OPS-011 | An execution that has failed or was cancelled can be done again as an action, with its own input and under an id that is given. Whoever decided or proposed it is the caller of the new one, in the tenant of the first one, and is not asked whether they may start the workflow. One with a stream has nobody to hand its items to, and cannot. The start and a note in the journal of the first one are written together, or neither is. The function for the application leaves the same note. |
| OPS-012 | A proposal can be turned down by any person, and by whoever made it, also by an automated tool. Nothing changes for the execution. |
| OPS-013 | A value that a person has given for a step can be given again, with approval, as long as nothing has used it: no step after it has begun, no choice was made with it, and the execution goes on with the same definition and has not ended. The last value counts. A value that is not of the type of the result does not end an execution: it waits for a person. |
| OPS-014 | The history of an execution has every record with its time, what happened, to which step, in which attempt, who did and approved it, the reason, and the other execution it is about. It has no value and needs no key, and a record that this version cannot read is there as one. |
| OPS-015 | Executions can be listed by workflow, state, tenant, parent, whether they have ended and for how long nothing was written, in the order of their ids and at most 500 at once, with where to go on. A caller of a tenant sees none of another one. |
| OPS-016 | The explanation says how far each step has come, and for each decision about a step how the execution stands once it is made and which steps are undone then, without doing anything. |
| OPS-017 | The runners that have given a sign of life lately can be listed with their definitions, and the definition of an execution can be read. A caller of a tenant does not hear where runners run, and a runner can be asked which executions of all tenants it could not go on with. |
