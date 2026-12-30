---
title: An API over HTTP
description: Routes, what they read and answer, what is done around them, and the contract they make
---

`ranvier-http` is a thin server. It does not need a workflow, and a workflow does not need it: with
[`Client`](/start/) any other server can start executions.

The example is a shelf with books.

```sh
cargo run -p example-hello
curl localhost:3000/books -H 'content-type: application/json' -d '{"title": "Ulysses"}'
curl 'localhost:3000/books?limit=2'
```

## A handler is a function

```rust title="examples/hello/src/main.rs" items="place show take nowhere"
async fn place(
    State(shelf): State<Shelf>,
    Valid(Json(book)): Valid<Json<Book>>,
) -> Created<Placed> {
    let mut books = shelf.books();
    let id = books.last_key_value().map_or(1, |(id, _)| id + 1);
    books.insert(id, book.clone());
    let placed = Placed { id, book };
    // An error says that nobody listens.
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

Its arguments are taken out of the request, from left to right. The first that does not fit is the answer, and
the function is not called.

| Argument | |
|---|---|
| `State<T>` | The resources of your application, as an `Arc<T>`. |
| `Json<T>` | The body, up to 2 MiB. The request has to say that it is JSON. |
| `Multipart<T>`, `Parts<T>` | [A form with files](/guides/uploads/): all of it, or while it arrives. |
| `Path<T>` | The parameters of the path: a struct with their names, a tuple in their order, or the value itself if there is one. |
| `Query<T>` | The query, as a struct. A name that is there several times fills a list. |
| `PageQuery<MAX>` | `?limit=` and `?after=`, for a part of a list. |
| `Extension<T>` | What a layer has put into the request. |
| `Bytes`, `Body` | The body, whatever it is: all of it, or while it arrives. |
| `HeaderMap`, `Method`, `Uri` | What the request says there. |
| `Cookies`, `ClientIp` | The cookies, and [where it comes from](/guides/signing-in/#where-a-request-comes-from). |

What it returns is the answer: `Json`, `Created`, `NoContent`, `Page`, `Sse`, `Redirect`, `Html`, a text, or a
`Result` of two of them. `Status<202, _>` gives one another status, and a tuple with a `HeaderMap` more headers. A `Problem`
is an error in the form of [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457):

```json
{"title": "Not Found", "status": 404, "detail": "there is no such book"}
```

Do the clients of your application know another form already? A layer around all routes finds the `Problem` of every error
among the `extensions()` of the response, also of those that you have not made, and can write another body.

Your own types can be arguments and answers too: implement `FromRequest` and `Reply`.

## Values that follow rules

With the feature `validator`, `Valid` around `Json`, `Multipart`, `Path` or `Query` also looks at the rules that the type has
for the crate of that name:

```rust title="examples/hello/src/main.rs" items="Book"
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Validate)]
struct Book {
    #[validate(length(min = 1, max = 200))]
    title: String,
    author: Option<String>,
}
```

If a rule is broken, the answer is a 422 with all of them, and where they are:

```json
{
  "title": "Unprocessable Entity", "status": 422, "detail": "some values do not follow the rules",
  "errors": [{"pointer": "/title", "code": "length"}]
}
```

## A list has an end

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
    // One more than asked for says whether there is another page.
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

Whoever asks for more than 100 gets 100. `next` is a text that means something only to you. Here it is the last
number, so that a book that is placed meanwhile moves nothing.

## Events as they happen

An `Sse` sends events for as long as the client listens. A browser reads them with `EventSource`:

```rust title="examples/hello/src/main.rs" items="news"
/// Every book that is placed from now on.
async fn news(State(shelf): State<Shelf>, stopping: Stopping) -> Sse<Placed> {
    let mut news = shelf.news.subscribe();
    let news = Sse::new(async move |events| {
        loop {
            match news.recv().await {
                Ok(placed) => events.send(Event::new(placed)).await,
                // Whoever takes them too slowly misses some.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            }
        }
    });
    news.until(stopping)
}
```

Each event has a value as JSON, and can have a name and an id. `send` waits until the client has taken those before it. If
the client goes away, everything in the block is dropped. `until(stopping)` ends the events when the server stops, see
[Running and stopping](/guides/running/#what-has-no-end).

If the block returns, the answer is at its end, and a browser connects anew. So if there is nothing more to come, say that
with an event of its own.

## Around the handlers

A policy is done around the handlers of a group. It can let nobody through, and says so in the contract:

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

`require::<User>()` is a policy that is there already: it calls the handlers only if a `User` can be taken out of
the request. [Who asks](/guides/signing-in/) shows such a `User`, and the policies that an application for browsers
needs, and [how to limit](/guides/signing-in/#how-often) how often somebody can ask. `TimeLimit` is [for handlers that take too long](/guides/running/#a-limit-for-the-time).

A layer of [tower](https://docs.rs/tower-http), such as one that compresses, can be used as it is. It does not know
the routes, and what it answers itself is not in the contract.

`recommended()` puts around everything what an application for people with a browser should have: `SafeHeaders`,
`OwnSite` and a `TimeLimit` of 30 seconds.

These layers of `tower-http` are tested with it, all at once. Write them in this order, from the outside to the inside:

| Layer | Worth knowing |
|---|---|
| `SetRequestIdLayer`, `TraceLayer`, `PropagateRequestIdLayer` | Every answer has the id, also a 404. |
| `CorsLayer` | For pages on another host. Name that host for `OwnSite` too: `OwnSite::only().and(…)` instead of `recommended()`. |
| `CompressionLayer` | It leaves events alone, so that they arrive when they happen. |
| `RequestDecompressionLayer` | The limit for a body counts what comes out. |

A request goes through them in this order, and its answer back:

1. the layers, in the order they are written;
2. the search for the route;
3. the policies, those of the outer group first;
4. the arguments, from left to right, and the handler.

They are around all routes of their group, wherever between them they are written. What has no route goes through
the layers and policies of the outermost group too.

`service("/files", …)` gives everything below a prefix to a service of tower, such as `ServeDir`. To let only some
people have the files, put it in a group with a `require`.

## The contract

`contracts()` says of every route what it reads and what it answers. The types say most of it. What they cannot
say, such as when there is a 404, is in `Route`. It needs no resources, so a test can compare it:

```rust title="examples/hello/src/tests.rs" items="the_contract_says_what_can_come"
/// It needs no shelf: a document for clients can be made of this in CI.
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

What cannot work is found before anything is served, and panics: two handlers for the same path, two arguments that
both take the body, or a `Path` with a name that the path does not have.

## A document for clients

`ranvier-openapi` makes an OpenAPI 3.1 document of the contract:

```rust title="examples/hello/src/main.rs" items="document all"
/// What clients are made of.
fn document() -> Result<Document, OpenApiError> {
    OpenApi::new("Shelf", "1.0.0").document(&routes().contracts())
}

/// Everything that is served, also the document itself.
fn all() -> Result<Routes<Shelf>, OpenApiError> {
    let document = document()?;
    let show = move || std::future::ready(Untyped(document.clone()));
    Ok(routes().get(Route::new("/openapi.json").internal(), show))
}
```

It is an error if a client could not make sense of it: two types with the same name, or a handler that returns a
`Response` and does not say what is in it. Say it with `Route::answers`, or that the route is `internal()`.

Keep the document as a file. Then a review shows what changes for clients:

```rust title="examples/hello/src/tests.rs" items="the_document_is_current"
/// A review shows what changes for clients.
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

`UPDATE_OPENAPI=1 cargo test` writes it anew.

Any generator that knows OpenAPI 3.1 can make a client of it. Every commit of Ranvier is checked with
[Orval](https://orval.dev), whose clients ask a real server and look at what comes back, and with
[openapi-typescript](https://openapi-ts.dev). Two things to know:

- A field with `#[serde(default)]` can be left out in a request, and is always there in an answer. So such a type is
  there twice, `Person` and `PersonInput`. For `openapi-typescript`, set `--default-non-nullable=false`: otherwise
  it wants the field in requests too.
- A number over 2<sup>53</sup> is not exact in JavaScript. Send such an id as a text.

- The type of the events of an `Sse` is in the document, but OpenAPI 3.1 cannot say that a body consists of them. Read
  them with `EventSource`, and use the type for what is in each.

## Testing it

`ask` answers a request without a connection:

```rust title="examples/hello/src/tests.rs" items="ask a_closed_shelf_can_be_looked_at"
/// Asks without a connection.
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
