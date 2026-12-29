# Encrypted values

| Rule | |
|---|---|
| ENC-001 | With a codec no value is written as it is: not the input, not a result, a position, the answer of a signal, what a person says that has happened, nor what an upgrade makes of a value. Ids, names, states, reasons, callers and times are readable. |
| ENC-002 | An execution keeps the key it was started with, and one that a step waits for has the key of its parent. Another key is for new executions only. One that was started without a codec stays readable to its end. |
| ENC-003 | Without its key, or without a codec, an execution waits for a person, and says so. Nothing about it can be decided but to close it as it is, and a cancellation is only noted. Once the key is there it goes on within a minute. |
| ENC-004 | A key service that does not answer is like a store that does not: nobody has to decide anything, and the execution is tried again after five seconds. Nothing is locked while a key is waited for. |
| ENC-005 | An encrypted value opens only where it was written. In another execution, as another record or as the result of another step it cannot be read. |
| ENC-006 | A store can be told, for good, to take only encrypted executions. When that has returned, no process without a codec starts one any more, not even in a transaction that is open already. A step can still start one that it waits for. |
| ENC-007 | The form of the keyring is fixed: a byte 1, a nonce of 12 bytes, and the value and its tag from AES-256-GCM. The key of an execution comes from the key of the application with HKDF-SHA256, and the place is authenticated. |
