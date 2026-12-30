# Definitions, names and the journal

| Rule | |
|---|---|
| DEF-001 | The name of a workflow, step, lane, signal or schedule has 1 to 100 bytes, no `/`, `*`, `~`, `@`, space or control character, and is not a number. |
| DEF-002 | The id an application gives an execution has 1 to 255 bytes, no `/`, space, control character or character that nobody sees (such as one that turns the direction of the line around), and does not start with `~`. |
| DEF-003 | The fingerprint of a definition does not contain what has its default value, nor retries, time limits, and how many lanes go on at once. The fingerprint of a given definition never changes. |
| DEF-004 | A different name, kind, undo, step that is done instead, lane, choice, workflow of a child, `hold_on_refusal`, `optional` or version, or that a signal is not for everybody, gives a different fingerprint. |
| DEF-005 | A definition is stored as JSON in the order it was written, with what is not the default. |
| DEF-006 | A definition with a name that is not allowed, two steps or lanes of the same name, two undos or two steps that are done instead panics while it is built. |
| DEF-007 | A workflow with a step that is a transaction cannot be given to a runner whose store is no database. |
| DEF-008 | A time or a time limit of 0 or of more than 100 years, a stream without room for an item, and an `each` that lets no lane go on, panic while the definition is built: a limit that no clock can show would be none. |
| JRN-001 | A record is stored as its kind and a body in JSON. |
| JRN-002 | A value is stored and read back as the same text: numbers of any size, the order of keys, and `\u0000`. |
| JRN-003 | The texts of the records are the format of the store. |
| JRN-004 | Records are read with the definition they were written with. Where another definition took the execution over, the state is carried over into that one; the journal is not changed. |
| JRN-005 | A journal that cannot have come from its definition is refused, with the step that does not fit. |
| JRN-006 | An execution is ready, running, waiting, paused, held or over, and says at which step. If a step waits for a person, it is held and says why. |
| JRN-007 | No log and no reason that the library writes quotes a value, also if it cannot be read or written: they say where it is. What a step gives as its reason is written as it is. |
| JRN-008 | As long as the format of the store is the same, a version reads what every earlier one has written, and does next what that one would have done. The tables are the same as well, and the names and texts in a shelf. |
