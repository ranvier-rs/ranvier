# HTTP

| Rule | |
|---|---|
| HTT-001 | A handler is an async function. Its arguments are taken out of the request from left to right; the first that cannot be is the answer, and the function is not called. |
| HTT-002 | A path without a route is answered with 404, and a method without a handler with 405 and the methods there are. `HEAD` is answered like `GET`, without the body. |
| HTT-003 | JSON is read only if the request says that it is `application/json` or `application/…+json`: otherwise the answer is 415. A body that is not JSON, or not what is expected, is a 400, and one of more than 2 MiB a 413. It is not read further than that. |
| HTT-004 | Two routes that could answer the same request are found when they are registered: that panics. |
| HTT-005 | An error is `application/problem+json` (RFC 9457) with its status, the name of the status and a text. A response that cannot be written as JSON is a 500, and its cause is only in the log. |
| HTT-006 | An address that cannot be used is an error before anything runs. When the server is told to stop, it takes no more connections, answers the requests that are under way, and cuts those that take longer than the limit. |
