# Traces and metrics

`ranvier-observe`. The core only makes spans, and keeps the `traceparent` that an execution was started with.

| Rule | |
|---|---|
| OBS-001 | Every attempt at a step or an undo is a span with the execution, the workflow, the step, the number of the attempt and what came of it, and the end of an execution is one too. All of them belong to the trace that the execution was started in, whenever and wherever they run, and so do those of the executions its steps wait for. One that nobody asked for has a trace of its own. An attempt that has failed for now or whose end is not known, and an execution that has failed, are errors. A refusal is not. |
| OBS-002 | If only a share of the traces is kept, a trace is there as a whole or not at all. The metrics count everything. |
| OBS-003 | A `traceparent` that is not exactly as the W3C has it is as if there were none. |
| OBS-004 | A value whose name has a word for a secret in it, or one that the application adds, does not leave the process, however the name is written: not as an attribute of a span, of an event or of a link, and not as the label of a number, which is then not counted at all. Texts are not looked at. |
| OBS-005 | The attempts at steps are measured by workflow, step and outcome (`completed`, `refused`, `temporary`, `unknown` or `stopped`), and the ends counted by workflow and state. The numbers of the application are there as well. All of them are sent to the collector and can be asked for as Prometheus reads them, with the name of the service. |
| OBS-006 | Every minute it is counted how many executions wait for a person, and how many could go on for a minute and no runner does. A workflow that had some and has none now has 0. |
| OBS-007 | The service runs whether or not the collector answers. If the last of what there is to tell cannot be sent before the end, that is an error. |
| OBS-008 | Settings that make no sense are an error at once, and no error and no debug text has a header or a password in it. |
| OBS-009 | A request over HTTP is a span and a number with its method, the template of its route and its status. Nothing a client makes up becomes a label. The trace of a client is gone on with only if the application says that its clients are services of its own. A request that nobody waits for any more is counted too. |
