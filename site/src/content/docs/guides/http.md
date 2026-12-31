---
title: Building an HTTP API
description: Routes, extractors and responses, policies and layers, and the contract that becomes an OpenAPI document
---

`ranvier-http` is a lightweight HTTP server. You can use it without workflows, and workflows do not need it: any other
server can start executions with [`Client`](/start/).

The example is an API for a bookshelf.

```sh
cargo run -p example-hello
curl localhost:3000/books -H 'content-type: application/json' -d '{"title": "Ulysses"}'
curl 'localhost:3000/books?limit=2'
```

## Handlers are functions

```rust title="examples/hello/src/main.rs" items="place show take nowhere"
async fn place(
    State(shelf): State<Shelf>,
    Valid(Json(book)): Valid<Json<Book>>,
) -> Created<Placed> {
    let mut books = shelf.books();
    let id = books.last_key_value().map_or(1, |(id, _)| id + 1);
    books.insert(id, book.clone());
    let placed = Placed { id, book };
    // An error only means that nobody is listening.
    _ = shelf.news.send(placed.clone());
    Created::new(placed).at(format!("/books/{id}"))
}

async fn show(State(shelf): State<Shelf>, Path(id): Path<u32>) -> Result<Json<Book>, Problem> {
    let book = shelf.books().get(&id).cloned();
    book.map(Json).ok_or_else(nowhere)
}

async fn take(State(shelf): State<Shelf>, Path(id): Path<u32>) -> Result<NoContent, Problem> {
    let book = shelf.books().remove(&id);
    book.map(|_| NoContent).ok_or_else(nowhere)
}

fn nowhere() -> Problem {
    Problem::new(404, "there is no such book")
}
```

Each argument is an extractor: it is extracted from the request, from left to right. If one cannot be extracted, its
error becomes the response, and the handler is not called.

| Argument | What it extracts |
|---|---|
| `State<T>` | Your application's shared state, as an `Arc<T>`. |
| `Json<T>` | The body, up to 2 MiB. The `content-type` of the request must be JSON. |
| `Multipart<T>`, `Parts<T>` | [A form with files](/guides/uploads/): all at once, or part by part as it arrives. |
| `Path<T>` | The path parameters: a struct with their names, a tuple in their order, or the value alone if there is only one. |
| `Query<T>` | The query string, as a struct. A name that appears several times fills a list. |
| `PageQuery<MAX>` | `?limit=` and `?after=`, for one page of a list. |
| `Extension<T>` | A value that a layer has added to the request. |
| `Bytes`, `Body` | The body, of any type: all at once, or as it arrives. |
| `HeaderMap`, `Method`, `Uri` | The headers, method and URI of the request. |
| `Cookies`, `ClientIp` | The cookies, and the [client's IP address](/guides/signing-in/#client-addresses-behind-a-proxy). |

The return value is the response: `Json`, `Created`, `NoContent`, `Page`, `Sse`, `Redirect`, `Html`, a string, or a
`Result` of two of these. `Status<202, _>` sets a different status code, and a tuple with a `HeaderMap` adds headers.
A `Problem` is an error in the format of [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457):

```json
{"title": "Not Found", "status": 404, "detail": "there is no such book"}
```

Do your clients already expect another error format? A layer around all routes can find the `Problem` of every error in
the response's `extensions()`, even of errors that Ranvier made rather than your code, and write a different body.

Your own types can be extractors and responses too: implement `FromRequest` and `Reply`.

## Validating input

With the `validator` feature, wrapping `Json`, `Multipart`, `Path` or `Query` in `Valid` also checks the rules that
the type declares with the `validator` crate:

```rust title="examples/hello/src/main.rs" items="Book"
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Validate)]
struct Book {
    #[validate(length(min = 1, max = 200))]
    title: String,
    author: Option<String>,
}
```

If a rule is broken, the response is a 422 that lists every broken rule and where it is:

```json
{
  "title": "Unprocessable Entity", "status": 422, "detail": "some values do not follow the rules",
  "errors": [{"pointer": "/title", "code": "length"}]
}
```

## Pagination

```rust title="examples/hello/src/main.rs" items="Search list"
#[derive(Deserialize, JsonSchema)]
struct Search {
    /// Only the books of this author.
    author: Option<String>,
}

async fn list(
    State(shelf): State<Shelf>,
    Query(search): Query<Search>,
    page: PageQuery<100>,
) -> Result<Page<Placed>, Problem> {
    let after = page.after.map_or(Ok(0), |after| after.parse());
    let after: u32 = after.map_err(|_| Problem::new(400, "there is no such page"))?;
    let books = shelf.books();
    let by_author = |book: &Book| search.author.is_none() || book.author == search.author;
    let found = books.iter().filter(|it| *it.0 > after && by_author(it.1));
    let found = found.map(|(id, book)| Placed {
        id: *id,
        book: book.clone(),
    });
    // Fetching one more than requested shows whether there is another page.
    let mut items: Vec<_> = found.take(page.limit as usize + 1).collect();
    let has_more = items.len() > page.limit as usize;
    items.truncate(page.limit as usize);
    let next = items
        .last()
        .filter(|_| has_more)
        .map(|it| it.id.to_string());
    Ok(Page { items, next })
}
```

A request for more than 100 items gets 100. `next` is a cursor: a string that only your handler needs to understand.
Here it is the last ID returned, so a book added between two requests does not shift the pages.

## Server-sent events

An `Sse` sends events for as long as the client listens. A browser reads them with `EventSource`:

```rust title="examples/hello/src/main.rs" items="news"
/// Every book that is placed from now on.
async fn news(State(shelf): State<Shelf>, stopping: Stopping) -> Sse<Placed> {
    let mut news = shelf.news.subscribe();
    let news = Sse::new(async move |events| {
        loop {
            match news.recv().await {
                Ok(placed) => events.send(Event::new(placed)).await,
                // A client that reads too slowly misses some.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
    news.until(stopping)
}
```

Each event has a JSON value, and can have a name and an ID. `send` waits until the client has received the earlier
events. If the client disconnects, everything in the block is dropped. `until(stopping)` ends the events when the server
shuts down; see [Running and shutting down a server](/guides/running/#streams-and-long-requests).

When the block returns, the response ends and the browser reconnects. So when nothing more will come, tell the client
with an event of its own.

## Policies and layers

A policy wraps the handlers of a group. It can reject requests, and its possible responses are added to the
contract:

```rust title="examples/hello/src/main.rs" items="WhileOpen routes"
/// Nothing is placed or taken while the shelf is closed.
struct WhileOpen;

fn routes() -> Routes<Shelf> {
    let show_one = Route::new("/{id}")
        .summary("One book")
        .refuses(404, "there is no such book");
    let take_one = Route::new("/{id}")
        .summary("Takes a book away")
        .refuses(404, "there is no such book");
    let changes = Routes::new()
        .post(Route::new("/").summary("Places a book"), place)
        .delete(take_one, take)
        .policy(WhileOpen);
    let books = Routes::new()
        .get(Route::new("/").summary("The books"), list)
        .get(
            Route::new("/news").summary("Books as they are placed"),
            news,
        )
        .get(show_one, show)
        .nest("/", changes);
    Routes::new()
        .nest("/books", books)
        .layer(CompressionLayer::new())
}
```

`require::<User>()` is a built-in policy: it calls the handlers only if a `User` can be extracted from the request.
[Authentication and authorization](/guides/signing-in/) shows how to write such a `User`, the policies that a browser
application needs, and [rate limiting](/guides/signing-in/#rate-limiting). `TimeLimit` sets a
[timeout for slow handlers](/guides/running/#request-timeouts).

A [tower](https://docs.rs/tower-http) layer, such as one for compression, can be used as it is. A layer does not know
the routes, so responses that it produces itself are not in the contract.

`recommended()` wraps everything in what a browser application should have: `SafeHeaders`, `OwnSite` and a 30-second
`TimeLimit`.

These `tower-http` layers are tested together with `recommended()`, all in one stack. Add them in this order, from the
outermost to the innermost:

| Layer | Worth knowing |
|---|---|
| `SetRequestIdLayer`, `TraceLayer`, `PropagateRequestIdLayer` | Every response has the request ID, even a 404. |
| `CorsLayer` | For pages on another origin. Allow that origin in `OwnSite` too: use `OwnSite::only().and(…)` instead of `recommended()`. |
| `CompressionLayer` | It does not compress server-sent events, so they arrive as they happen. |
| `RequestDecompressionLayer` | The body size limit applies to the decompressed body. |

A request passes through these stages in this order, and its response goes back in reverse:

1. the layers, in the order they are added;
2. route matching;
3. the policies, those of the outer group first;
4. the extractors, from left to right, and then the handler.

Layers and policies apply to all routes of their group, wherever they appear in the chain. A request that matches no
route still passes through the layers and policies of the outermost group.

`service("/files", …)` passes everything below a path prefix to a tower service, such as `ServeDir`. To serve the files
only to some users, put it in a group with a `require` policy.

## The contract

`contracts()` describes every route: what it reads and which responses it can return. Most of this comes from the
types. What the types cannot express, such as when a route returns 404, is declared on `Route`. Building the contract
needs no application state, so a test can check it:

```rust title="examples/hello/src/tests.rs" items="the_contract_says_what_can_come"
/// It needs no shelf, so CI can generate the document for clients from this.
#[test]
fn the_contract_says_what_can_come() {
    for contract in routes().contracts() {
        let answers = contract.answers.iter().filter_map(|answer| answer.status);
        let answers: Vec<u16> = answers.map(|status| status.as_u16()).collect();
        let method = contract.method.unwrap();
        let expected: &[u16] = match (method.as_str(), contract.path.as_str()) {
            ("GET", "/books") => &[400, 200],
            ("GET", "/books/news") => &[200],
            ("GET", "/books/{id}") => &[404, 400, 200],
            ("POST", "/books") => &[400, 408, 413, 415, 422, 201, 503],
            ("DELETE", "/books/{id}") => &[404, 400, 204, 503],
            other => panic!("{other:?}"),
        };
        assert_eq!(answers, expected, "{method} {}", contract.path);
    }
}
```

Routes that cannot work make the server panic before it serves anything: two handlers for the same path, two
extractors that both read the body, or a `Path` field whose name the path does not have.

## A document for clients

`ranvier-openapi` turns the contract into an OpenAPI 3.1 document:

```rust title="examples/hello/src/main.rs" items="document all"
/// The document from which clients are generated.
fn document() -> Result<Document, OpenApiError> {
    OpenApi::new("Shelf", "1.0.0").document(&routes().contracts())
}

/// Everything that is served, including the document itself.
fn all() -> Result<Routes<Shelf>, OpenApiError> {
    let document = document()?;
    let show = move || std::future::ready(Untyped(document.clone()));
    Ok(routes().get(Route::new("/openapi.json").internal(), show))
}
```

Building the document fails if clients could not make sense of it: for example, two types with the same name, or a
handler that returns a raw `Response` without declaring what it contains. Declare it with `Route::answers`, or mark the
route `internal()` to leave it out of the document.

Commit the document as a file. Then code review shows what changes for clients:

```rust title="examples/hello/src/tests.rs" items="the_document_is_current"
/// A code review then shows what changes for clients.
#[test]
fn the_document_is_current() {
    let document = document().unwrap();
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/openapi.json");
    if std::env::var_os("UPDATE_OPENAPI").is_some() {
        document.write_file(file).unwrap();
    }
    document.check_file(file).unwrap();
}
```

`UPDATE_OPENAPI=1 cargo test` writes the file again.

Any generator that supports OpenAPI 3.1 can generate a client from it. Every Ranvier commit is tested with
[Orval](https://orval.dev), whose generated clients send requests to a real server and check the responses, and with
[openapi-typescript](https://openapi-ts.dev). Three things to know:

- A field with `#[serde(default)]` can be left out of a request, and is always present in a response. So such a type
  appears twice in the document, as `Person` and `PersonInput`. For `openapi-typescript`, set
  `--default-non-nullable=false`: otherwise it makes the field required in requests too.
- JavaScript cannot represent integers above 2<sup>53</sup> exactly. Send such IDs as strings.
- The document has the type of an `Sse`'s events, but OpenAPI 3.1 cannot express that a body is a stream of them. Read
  the events with `EventSource`, and use the type for the data in each one.

## Testing routes

`Endpoint::ask` handles a request in memory, without a network connection:

```rust title="examples/hello/src/tests.rs" items="ask a_closed_shelf_can_be_looked_at"
/// Sends a request without a network connection.
async fn ask(endpoint: &Endpoint, method: &str, path: &str, body: &str) -> Response {
    let request = http::Request::builder().method(method).uri(path);
    let request = request.header("content-type", "application/json");
    let body = Body::from(body.to_owned());
    endpoint.ask(request.body(body).unwrap()).await
}

#[tokio::test]
async fn a_closed_shelf_can_be_looked_at() {
    let shelf = Arc::new(Shelf::default());
    let endpoint = routes().with_state(shelf.clone());
    shelf.is_closed.store(true, Ordering::Relaxed);
    let placed = ask(&endpoint, "POST", "/books", r#"{"title": "Beowulf"}"#).await;
    assert_eq!(placed.status(), 503);
    assert_eq!(ask(&endpoint, "GET", "/books", "").await.status(), 200);
}
```
