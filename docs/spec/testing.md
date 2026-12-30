# Testing an application

| Rule | |
|---|---|
| TST-001 | A test can let the process of the runner die before and after everything it writes, one place after the other, and first not at all. Another process goes on at once. If the test fails, the place is printed. |
| TST-002 | A test can answer for the people: for every step that waits for a decision, also in the executions that were started for its steps, with the idempotency key to look for. |
| TST-003 | If an execution and those it waits for have nothing to do before a certain time, the clock of a store in memory goes there at once. A test can move it, too, and set it to a date. |
| TST-004 | Whether a database can be a shelf can be tested: texts come back as they were and in the order of the bytes of their names, what was dropped was never there, and of transactions at the same time none loses a write, decides on what is old, misses what is new, comes too late for what another one has changed, or sees half of another one. One that was in the way of another says so. |
