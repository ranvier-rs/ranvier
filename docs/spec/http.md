# HTTP

| Rule | |
|---|---|
| HTT-001 | A handler is an async function. Its arguments are taken out of the request from left to right; the first that cannot be is the answer, and the function is not called. |
| HTT-002 | A path without a route is answered with 404, and a method without a handler with 405 and the methods there are. `HEAD` is answered like `GET`, without the body. |
| HTT-003 | JSON is read only if the request says that it is `application/json` or `application/…+json`: otherwise the answer is 415. A body that is not JSON, or not what is expected, is a 400, and one of more than 2 MiB a 413. It is not read further than that. |
| HTT-004 | Two routes of which none is meant more than the other are found when they are registered: that panics. A name that is written out in a path comes before a parameter in its place, in whatever order they are registered. |
| HTT-005 | An error is `application/problem+json` (RFC 9457) with its status, the name of the status and a text. A response that cannot be written as JSON is a 500, and its cause is only in the log. |
| HTT-006 | An address that cannot be used is an error before anything runs. When the server is told to stop, it takes no more connections, answers the requests that are under way, and cuts those that take longer than the limit. |
| HTT-007 | A handler that panics is answered with 500, and the connection goes on with the next request. What the panic said is not in the answer. |
| HTT-008 | A client has 30 seconds for the headers of a request and for every next part of a body that is read as JSON; after that the answer is 408. |
