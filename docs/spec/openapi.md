# OpenAPI

| Rule | |
|---|---|
| OAS-001 | A document has every route that is not internal, with what its contract says: what it reads, what it answers, and the types of both. It has nothing else. |
| OAS-002 | What would be wrong or unclear in a document is an error, and there is no document: a route for any method, one that does not say what it answers if it works, one that is there twice or has the id of another, and paths that differ only in the names of their parameters. The error has all of them. |
| OAS-003 | A type is there once, with its name. One that looks different when it is read is there twice: `User` in answers and `UserInput` in requests. Different types with the same name are an error. |
| OAS-004 | Every field of the type of a path or a query is a parameter. What is optional can be left out, and is not `null`. A field that is no value and no list of values is an error. |
| OAS-005 | A file is current if it has the same content, however it is laid out. If not, the error says where the two differ. |
| OAS-006 | An operation says how a client can prove who it is: every way in which each guard on its way is content. Two ways with the same name and a different meaning are an error. |
| OAS-007 | An answer that is a stream of events is a text, and the type of what is in each event is there as `x-item-schema`. |
