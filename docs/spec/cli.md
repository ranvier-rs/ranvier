# The command line

`ranvier-cli`, the program `ranvier`. `ranvier ops` is a client of the [operations API](inspector.md) and knows nothing that it does not say.

| Rule | |
|---|---|
| CLI-001 | The address of the server is an argument or in the environment, the token in the environment or in a file, and never an argument. The token goes to that server only: no redirect is followed, and over `http://` to another computer nothing is sent unless one says that this is meant. |
| CLI-002 | Before anything else it asks who is there. If that is no Inspector, or has no version of the API that this program knows, it says so and does nothing. What it does not know in an answer does not matter. If it cannot know whether a change has arrived, it says that too. |
| CLI-003 | Every decision is a command of its own, which needs the revision one has looked at and a reason. The answer says whether it is done or how another person approves it, and if the execution has changed since, which revision it has now. |
| CLI-004 | It ends with 0 if all is well, with 1 if the answer is no (the server refuses, an execution cannot go on, the audit log is not as it was, a definition has changed), with 2 if it cannot be asked like this, and with 3 if nobody could answer. |
| CLI-005 | Answers go to the output and everything else to the errors. With `--json` both are as the server gave them. Without it, no text that comes from others can move the cursor or change the direction of a line. |
| CLI-006 | `show` says what can be done as commands that can be pasted, whatever the ids are. |
| CLI-007 | Lists say how to go on if there is more. |
| CLI-008 | `mcp` serves an automated tool over MCP. It looks and proposes, and has nothing to approve with. It does not begin with the credential of a person, and does not offer to propose if the credential may not. |
| CLI-009 | What a tool gets wrong is an answer to it, with the reason. An argument that nobody knows is an error. |
| CLI-010 | `schematic` compares definitions, from an application or from the Inspector, step by step. It says so if a definition has changed and its version has not. |
| CLI-011 | `new` makes a project of an example of the same version, without a network. It writes nothing over. |
