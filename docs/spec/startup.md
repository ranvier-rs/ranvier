# Before an application starts

| Rule | |
|---|---|
| CHK-001 | The check asks every part it is given and says everything at once that does not belong into production, each with an id. For production it is an error if one of them is in the way; for development it is not, and the report is the same. |
| CHK-002 | Somebody can accept what was found by its id, with a name, a reason and a last day. It stays in the report. If one of these is missing, the day is over, or the id is accepted twice, it is in the way. Some findings cannot be accepted. |
| CHK-003 | A client and a runner say whether their store forgets everything with the process, and a runner says whether a step can take longer than its grace and whether no workflow tells of trouble. |
