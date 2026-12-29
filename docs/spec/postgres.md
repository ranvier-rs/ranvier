# PostgreSQL

The store in PostgreSQL, and the steps that have a transaction. The rules of [running](runner.md) hold here
as well: the test of RUN-001 also runs against a database, with steps of every kind.

| Rule | |
|---|---|
| PGS-001 | A prefix names the tables, with or without a schema: `app`, `ops.app`, `"Ops".app`. It cannot contain anything but names, and one that PostgreSQL would cut off is refused. |
| PGS-002 | Tables are created only by `create`. `open` says so if there are none, or if they have another format. Several processes may create them at the same time. |
| PGS-003 | After a panic, the time limit, or a step that keeps its transaction, the server ends the connection: nothing the step left on it reaches anybody else, and no statement of it goes on. The pool opens another one. |
| PGS-004 | A step that sent `COMMIT` or `ROLLBACK` itself, whatever it did or answered after that, waits for a person, who alone can say what is there. It is not repeated, and to run it again needs approval. The same goes for an undo. |
| PGS-005 | A step may use savepoints and `SET LOCAL`. The journal is found whatever the step set, the `search_path` too. |
| PGS-006 | If the database refuses to commit, nothing of the step is there. A conflict with another transaction is a temporary failure; every other error is an accident. |
| PGS-007 | A connection that is lost during a step uses no attempt. The time limit of a step is not that of the write of its result. |
| PGS-008 | If somebody writes to the journal while a step runs, the step is still committed, with its transaction, and not done again. |
| PGS-009 | No lock outlives a process that is silent: the server ends a transaction in which nothing happens for the time limit of the step and that of the store together, and one of a runner for that of the store. |
| PGS-010 | Two connections of the pool are enough for any number of executions, and a runner that is alive is seen to be so even if the application uses all of them. |
| PGS-011 | A start, a request, a signal, an end and an execution that is given back are heard of at once in every process. Whoever does not hear of it finds it within five seconds. |
| PGS-012 | The row of an execution tells the application its state, without the journal. |
| PGS-013 | A repeated transaction hears a request, and the end of the process, between two rounds. It goes on after the last committed round, and none is repeated. A round adds no record to the journal. |
| PGS-014 | Lanes whose transactions end at the same time are committed one after the other, each with its record. |
| PGS-015 | An operation of the store has a time limit, 10 seconds if none is set, and a value a largest size, 1 MiB if none is set. |
| PGS-016 | A transaction of a runner that was taken for dead is rolled back if the execution has gone on without it. |
| PGS-017 | An execution can be started in a transaction of the application or of a step: it is there if the transaction is committed, and only then. It needs no second connection of the pool. A runner finds it within five seconds, or at once if it is told. |
| PGS-018 | A write that changes an execution and those it started locks the parent last. However their ends and cancellations overlap, none waits for the other in a circle. |
| PGS-019 | To look for work costs the same however many executions wait or have ended. |
