# Studio

`studio`, the operations of several services in a browser. It asks the [operations API](inspector.md) of each of them, and has no executions and no database of its own.

| Rule | |
|---|---|
| STU-001 | Without having logged in there is nothing but the pages themselves, without anything on them, and `/healthz`. The session is in a cookie that no script reads and that a browser sends only to this host and only from its own pages, and only over HTTPS unless the file says that there is none. Logging in makes a new session, whatever cookie the browser had. |
| STU-002 | A wrong name and a wrong password have the same answer. After 10 wrong ones from one address, or 200 for one name, within 10 minutes there is a 429 that says when to try again. Whoever gets it right is not counted. The file has hashes and no passwords. |
| STU-003 | A session ends when its owner logs out, 30 minutes after they did something last, 12 hours after they logged in, and when Studio starts anew. What a page asks by itself is nothing that they did. A request that was under way when they logged out does not bring it back. |
| STU-004 | A service is asked with the credential of Studio and in the name, for the tenant and with the roles of whoever has logged in. Nothing that a browser says about that is handed on. The journal has the person, and Studio as the `via`. |
| STU-005 | Only the operations API of the services in the file can be asked through it: no path and no redirect leads anywhere else, and no answer about the token of Studio reaches the browser as if it were about the session. |
| STU-006 | It says of each service who that one takes you for and whether you can approve, or why it cannot be used: because nobody answers, it does not know the token, or it has no version of the API that Studio knows. If nobody knows whether a change has arrived, it says that. |
| STU-007 | A request that changes something and comes from the page of another site is a 403. The browser is told to take scripts, styles and everything else from this host only, without exception. |
| STU-008 | What is wrong with the file, or with a token, is found before Studio starts, and is said without the token, the hash or the address. A token goes over `http://` to another computer only if the file says that this is meant. |
| STU-009 | The OpenAPI document of what Studio itself answers is a file, and the types of the pages are made of it and of that of the operations API. |
| STU-010 | A decision is about the revision that was on the page when the question was opened, whatever has come since. Where nobody can approve through Studio, operators see the command to approve with instead, also whoever has proposed it, and whoever only looks has nothing to click on. |
