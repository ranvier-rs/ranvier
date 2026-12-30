# The operations API

`ranvier-inspector`, over HTTP. What the actions mean is in [operate.md](operate.md).

| Rule | |
|---|---|
| INS-001 | Whoever has no credential gets a 401, and `/healthz` alone answers without one. There is no way to turn this off, also not for development. |
| INS-002 | A credential is a token of at least 32 characters and one caller, who has a tenant or is said to be for all of them. If one is not so, two have the same token, or there is none, there is no server. No error and no debug text has a token in it. |
| INS-003 | Everybody with a credential reads. Only the role `operator` changes something, others get a 403. An automated tool with that role can propose and take back actions, and nothing else. |
| INS-004 | Who has a tenant sees and changes the executions of that one only. For the others the answer is the same as if there were none. |
| INS-005 | A credential that may act for others says for whom with `ranvier-for`, `ranvier-for-tenant` and `ranvier-for-roles`: the person is then the caller, and the credential is the `via` of the journal. It is a 403 if the credential may not do so or not for that tenant, a role that it may not hand on is left out, and it is a 400 if the person or the tenant is missing. All tenants are `*`. |
| INS-006 | Who has a credential acting for them cannot approve, unless the credential says so. `/` tells whoever asks whether they can. If one does, that is found before the start, see [startup.md](startup.md). |
| INS-007 | A request that changes something and comes from the page of another site is a 403, and no page of another site can read an answer. |
| INS-008 | Lists come in pages, and `next` is the `after` of the next one. Times are RFC 3339 in UTC. |
| INS-009 | No answer has a value from a journal, but that of an action which waits for approval. Only an operator sees it: the others are told that there is one. |
| INS-010 | An action names the revision it is about. If the execution has changed since, it is a 409 with the revision it has now. The answer says whether the action is done or waits for approval. |
| INS-011 | Everybody sees what the store takes, and whether an execution has not ended. Only an operator of all tenants changes what it takes, with a reason. |
| INS-012 | A schedule can be held, with a reason, and released. It can be deleted if no runner has it. |
| INS-013 | The runners are those that are alive in all processes. The definitions they have, and the one an execution goes on with, are there as JSON. |
| INS-014 | An operator of all tenants can ask which executions the runners of this process cannot go on with. |
| INS-015 | `/` says which versions of the API there are and who the server takes the client for. The OpenAPI document of a version is a file, and the routes are as it says. Within a version it is only added to: what an earlier release of the library has promised or asked for stays. |
| INS-016 | If the store cannot be read, the answer does not say why. The log does. |
| INS-017 | If it is audited, every request of a credential that wants to change something is written down before it is done, also if whoever asks may not or may not act for whom it names, and once more with the status of the answer, and whether it is only proposed. An entry about an execution names its tenant. If the first cannot be written, nothing is changed and it is a 503. The value of an action is not written. |
| INS-018 | `/metrics` has what the application gives it, for every credential without a tenant. |
| INS-019 | Operators find the entries of the audit log, those of a tenant only its own, and those of all tenants ask whether it is as it was written. |
