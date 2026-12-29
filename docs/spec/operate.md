# What people decide

| Rule | |
|---|---|
| OPS-001 | A decision names the revision of the execution it was made on. If anything has been written since, it is refused with the revision there is now. |
| OPS-002 | A decision that could repeat an effect or leave one behind is proposed by one person and applied when another one approves that revision. Until then nothing changes. To run a step or an undo again that may happen twice, or that was rolled back, needs no approval. |
| OPS-003 | Whoever proposes does not approve, with whatever credential they come, and neither does who acts for them. Two people whose requests come through the same credential, such as that of a web application, are two people. An automated tool only proposes, whatever it is. |
| OPS-004 | A proposal is void as soon as anything else is written. |
| OPS-005 | The explanation of an execution says where it stands, which decisions are possible for which step, whether they need approval, the idempotency key the step or its undo has given away, what is proposed, with its value, and which steps wait for which signal, time or execution. |
| OPS-006 | A decision has a reason. One that does not fit how the step stands, or whose value is too large, is refused, and nothing is written. |
| OPS-007 | An execution cannot be paused as long as it needs the consumer of its stream. |
