# HTTP

| Rule | |
|---|---|
| HTT-001 | A handler is an async function. Its arguments are taken out of the request from left to right; the first that cannot be is the answer, and the function is not called. |
| HTT-002 | A path without a route is answered with 404, and a method without a handler with 405 and the methods there are. `HEAD` is answered like `GET`, without the body. A handler for any method answers those that have none of their own. |
| HTT-003 | JSON is read only if the request says that it is `application/json` or `application/…+json`: otherwise the answer is 415. A body that is not JSON, or not what is expected, is a 400, and one of more than 2 MiB a 413. It is not read further than that. |
| HTT-004 | Two routes of which none is meant more than the other are found when they are registered: that panics. A name that is written out in a path comes before a parameter in its place, in whatever order they are registered. |
| HTT-005 | An error is `application/problem+json` (RFC 9457) with its status, the name of the status and a text, and what the application adds. A response that cannot be written as JSON is a 500, and its cause is only in the log. |
| HTT-006 | An address that cannot be used is an error before anything runs. When the server is told to stop, it takes no more connections, answers the requests that are under way, and cuts those that take longer than the limit. |
| HTT-007 | A handler or a policy that panics is answered with 500, and the connection goes on with the next request. What the panic said is not in the answer. |
| HTT-008 | A client has 30 seconds until its first request is there, for the headers of each, and for every next part of a body that is read. After that the connection ends; if it is a body that is missing, the answer is 408. |
| HTT-009 | The parameters of a path are read by their names, in their order, or as the only one, and those of a query by their names. They are decoded first. A name that is there several times fills a list, and an empty value is nothing for an option. What does not fit is a 400 that names the parameter. A type that does not go with the parameters of the path is found before anything is served: that panics. |
| HTT-010 | A request goes through the layers, the search for the route, the policies of the outer groups and then of the inner ones, the arguments and the handler, and its answer back. Within a group layers and policies are in the order they are written, and around all its routes. The layers of a nested group come before its policies. A layer is applied once, however many routes there are. |
| HTT-011 | A value that its type keeps is taken once for each request, whoever asks for it. The body is not: two that take it, be they arguments or policies, are found before anything is served, and that panics. |
| HTT-012 | The routes of a group can be put below a prefix, also one with parameters. The `/` of the group is the prefix itself, and with the prefix `/` nothing changes. |
| HTT-013 | A borrowed service gets everything below its prefix, also the prefix itself, and with the path that is left without it and without the prefixes of the groups around it. One for `/` gets all that has no route of its own. The policies are around it. An application is such a service too. |
| HTT-014 | A layer can change the body of the request and of the answer. If it or a service fails, that is a 500, and the cause is only in the log. If it cuts a body off, that is a 413. |
| HTT-015 | The contract of a route has what its arguments read, what they and the handler can answer, and what the policies add. It is made without the resources of the application. |
| HTT-016 | What a handler returns has the status and the headers of its type, and is an error if it cannot be written. |
| HTT-017 | A part of a list has from 1 item up to the largest number the handler allows, whatever is asked for. |
| HTT-018 | What has no route goes through the layers and the policies of the outermost group all the same. They see that there is no contract. |
| HTT-019 | A value that is read but breaks a rule of its type is a 422. It names every rule that is broken, with the place as the client knows it, and never the value. The rules of the crate `validator` that a JSON Schema can say are in the contract too. |
| HTT-020 | A guard says in the contract how clients prove who they are, and that the answer is a 401 if they do not. The handler and its other arguments come after that. |
| HTT-021 | A cookie that the application sets is not for scripts, is only sent over HTTPS, and not with what other sites make a browser send, unless it says otherwise. No value can add anything to the header. What cannot be read of the cookies of a request does not hide the others, and of two with the same name the first counts. |
| HTT-022 | With `OwnSite`, a request that a page of another site makes a browser send is a 403, unless it only reads or that site is named. What says nothing of a page goes through. |
| HTT-023 | With `SafeHeaders`, every answer has them, also an error. One that the answer has already stays. |
| HTT-024 | The address of a client is the one that has connected. If that is a proxy that the server was told to trust, it is the last address in `x-forwarded-for` that is not one of these proxies. What is written before that is not believed. |
| HTT-025 | A `BodyLimit` holds for whatever reads the body in its group. The inner one counts. |
| HTT-026 | A server that has a `Health` goes on for its notice after it was told to stop, and is not ready meanwhile. Then it takes no more requests. One without does so at once. |
| HTT-027 | `/livez` is a 200 as long as the process answers. `/readyz` is a 503 if a check fails, panics or takes longer than 2 seconds, and says which. Why is only in the log. All checks are done at the same time, and at most once in a second, however many ask. |
| HTT-028 | An `Sse` sends each event as it comes, and nothing that a client does not take is made beforehand. If nothing comes for 15 seconds, it says so. What tells the events is dropped when the client goes away. |
| HTT-029 | Events and handlers without an end hear when the server takes no more requests. The server waits for whoever wants to hear it, also outside of a request, up to its limit. Events that have an end go on to it. |
| HTT-030 | With a `TimeLimit`, a handler that takes longer is dropped, and the answer is a 503. A body that has begun is not cut off. |
| HTT-031 | With `Tls`, a server speaks HTTPS only. A certificate that was renewed is used within a minute and a bit, and one that does not fit its key never. |
| HTT-032 | With the feature `http2`, a client can choose it over TLS or begin with it. Everything else is the same. A client that is gone without a word is found within a minute. |
| HTT-033 | With `Idempotency`, a request that comes again with its key is not done again: it gets the answer of the first, or a 409 as long as there is none. If it asks for something else it is a 422. The key of one person says nothing to another. |
| HTT-034 | A request with a key is done to its end although the client goes away, and the server waits for it when it stops. If it takes too long, or its answer is a refusal or an error, the next one is done. A cookie is not given again, and an answer that is too large or has no end is a 409. |
| HTT-035 | `recommended` is around everything, also around what has no route and what is refused. Compression, CORS, request ids, traces, files and compressed requests can be put around it, and each does what it does alone. |
