# Servers and runners in one process

| Rule | |
|---|---|
| SVC-001 | When a service is told to stop, its servers end first, then its runners, and at last the servers for operators. The runners go on until no request is left, so that one that waits for an execution gets its answer. |
| SVC-002 | If one of them ends with an error, or panics, the others end in the same order, and the service says what it was. |
| SVC-003 | It says how long its end can take: the longest server, the longest runner and the longest last server, one after the other. |
| SVC-004 | A request that waits for an execution longer than the server waits for the request is cut off. The execution stays, and another runner goes on with it. |
| SVC-005 | A store is ready if it answers. A runner is ready if it runs, and the store has taken a sign of life lately. |
| SVC-006 | The events of a workflow that hands out a stream go on to their end when the service stops, and the execution is not cancelled. |
