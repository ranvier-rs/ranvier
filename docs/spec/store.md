# What every store does

These hold for every store, whatever it is made of. The tests are in `crates/ranvier/src/testing/stores.rs` and run with
each store of the library, and with one that exists only for them.

| Rule | |
|---|---|
| STO-001 | A write is done as a whole if the execution still has the revision it was decided on, and not at all otherwise. Of several at the same moment one is done. Whether a write was done can be asked later. |
| STO-002 | What is read is what was written, as it was at one moment: the records in their order and with their times, the row of the execution, and how it ended. A write has a new revision, also without a record. |
| STO-003 | What belongs to a write in other executions is done with it or not at all: starting a child, asking another one to cancel, a note in one that has ended, and waking the parent. What has ended is not asked and not woken. |
| STO-004 | A store that is not open takes no new execution, and one that requires encryption takes none without it. What a step has started is taken. All other writes are done. |
| STO-005 | A runner gets executions with one of its definitions that have something to do now and belong to nobody, the longest waiting first. Nobody else gets one meanwhile, and one that nothing was written to is there again. |
| STO-006 | A runner that has given no sign of life for a while, or has left, has nothing any more: others get its executions. A sign of life tells it what belongs to it, by the clock of the store. |
| STO-007 | An execution whose definition no living runner has goes to one with a definition of the same workflow that was offered later, or, once nobody has cared for it for a while, to one with any. |
| STO-008 | Whoever listens to a store hears of a write, of its revision and of whom it is for, and that the mode has changed. It may miss some of it. |
| STO-009 | Executions are found by each part of a filter, in the order of their ids. Trouble is there until somebody has told of it, and only since somebody could. |
| STO-010 | Whatever was started for the steps of an execution is deleted with it or not at all. |
| STO-011 | A schedule changes only if it is as it was and nobody holds it, together with the start of its execution. |
| STO-012 | The rules about secrets, trouble, schedules and deleting hold for a store that uses nothing but the functions every store has. |
