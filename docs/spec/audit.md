# The audit log

`ranvier-audit`, in PostgreSQL.

| Rule | |
|---|---|
| AUD-001 | A prefix names the tables, with or without a schema, in small letters, digits and `_`. Tables are created only by `create`; `open` says so if there are none, or if a column is missing. |
| AUD-002 | An entry that is written in a transaction is there if that is committed, and only then. No transaction waits for another because of its entry, and one that is committed late is sealed later. |
| AUD-003 | The check finds an entry that was changed in any part, deleted, added to a seal or taken out of one after it was sealed, a seal that was changed or not made with one of the keys, and one that is missing before others. That entries are in a file is said with the key as well. |
| AUD-004 | An anchor gets every seal, in their order, until it says that it has it. Compared with what it has, the check also finds that the last seals are missing, or were made anew with the key. |
| AUD-005 | Entries that are older than an age are given away as files, a seal each, and deleted once the file is said to be safe. The seals stay, and with the keys a file can be checked without the database. Entries that are not as they were are not given away and not deleted. |
| AUD-006 | Any number of processes can seal at the same time. At its end one seals what is left. |
| AUD-007 | Entries are found by target, person, tenant, request and what they are, the last one first. The check says how many are not sealed, and since when, and up to which seal the entries are in files. |
| AUD-008 | No debug text has a key in it. A key that has a name keeps it. |
| AUD-009 | What is asked of the operations API is in the log twice: before it is done, and with what came of it. An entry about an execution has its tenant. Operators find the entries there, and ask for the check. |
| AUD-010 | The seals and the files of every earlier version can be checked, with the same keys. |
