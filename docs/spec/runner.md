# Starting and running

| Rule | |
|---|---|
| STA-001 | A start can be repeated: with the same id and the same input nothing happens, and the answer says so. Another input is an error, and so is an id of another workflow or another tenant. The order of the keys of an object does not matter. |
| STA-002 | For a client of a tenant only the executions of that tenant exist. Ids are shared by all tenants: a start tells that an id is taken, and nothing else about the execution that has it. |
| STA-003 | A start in the process of the runner waits for the result. The execution goes on if nobody waits any more. |
| STA-004 | A start in the process of the runner that comes before the runner runs waits for it. If the runner has stopped or was dropped, it is an error. |
| STA-005 | A workflow can say who may start it with which input. The answer is the same wherever the start comes from, and nothing is written if it is no. It is not asked for an execution that a step waits for or that tells of trouble. |
| STA-006 | An execution that has failed or was cancelled can be done again: a new one starts from the beginning with the same input, or what the upgrades to its version make of it, in the same tenant, by who asks for it, and says which one it does again. One that has not ended, has succeeded or was closed cannot, nor one with an answer that came too late and says that an effect may be left. |
| STA-007 | A store can ask for a tenant. Whoever has none can neither start, find, check nor delete an execution there, unless they say that they mean all tenants. |
| STA-008 | A credential can act for people, within a scope that is not a part of the request: its tenants, and the roles it may ask for. A credential of a tenant never leaves it, an automated tool makes the person one, and nobody acts for somebody who acts for somebody. What such a person starts, asks, sends or decides names the credential. |
| RUN-001 | Whenever a runner dies or a write gets no answer, before or after any write and any effect: no effect that must not happen twice does so, everything is undone that must be, the result is the same, and a person is asked only about a step that must not be repeated and was under way. A write that got no answer needs no person. |
| RUN-002 | A result and the start of the next step are one write. A workflow of N steps in a row takes N + 1 writes if it starts where it runs, and one more if not. |
| RUN-003 | After 30 seconds without a sign of life another runner takes the executions over. |
| RUN-004 | A runner begins no effect if its last confirmed sign of life was sent more than 20 seconds ago. |
| RUN-005 | The answer of a runner that was taken for dead settles a step that waits because of that. Otherwise it is only noted. |
| RUN-006 | The end of a process is not a cancellation. Nothing more begins, the answers of the steps under way are written, and the executions are given back at once. A step that takes longer than the grace is an accident. Without a setting the grace is the longest time limit of an effect that must not be repeated. |
| RUN-007 | A panic, the time limit and a result that is too large are accidents. The text of a panic is not written to the journal. |
| RUN-008 | A step can wait for the request to stop, and learns why. If it was asked to stop and does so without an effect, it has used no attempt, even if the reason is gone by then. An undo hears that the execution is paused or the process ends, and not of the cancellation that it follows. |
| RUN-009 | An execution with a value or a journal that cannot be read, from the beginning or since somebody else wrote to it, waits for a person, is tried again every minute, and stops no other. Nothing is written to its journal. |
| RUN-010 | A runner runs at most as many executions at the same time as it is told to. |
| RUN-011 | An execution that waits for its next attempt belongs to no runner. A cancellation does not wait for that time. |
| RUN-012 | A runner that finds an execution of its own that it does not drive goes on with it. |
| RUN-013 | While the store does not answer, nothing begins, and what is under way ends. When it answers again the runner goes on by itself, however long that took, and nobody has to decide anything because of it. |
