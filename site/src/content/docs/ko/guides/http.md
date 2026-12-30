---
translates: d29eace23f2be6d893e398c10740f09ff536c6e9
title: HTTP API
description: 경로, 읽는 것과 답하는 것, 그 둘레에서 하는 일, 그리고 거기에서 나오는 계약
---

`ranvier-http`는 얇은 서버입니다. 워크플로 없이도 쓸 수 있고, 워크플로도 이것 없이 쓸 수 있습니다. 다른 서버에서도
[`Client`](/ko/start/)로 실행을 시작할 수 있습니다.

예제는 책꽂이입니다.

```sh
cargo run -p example-hello
curl localhost:3000/books -H 'content-type: application/json' -d '{"title": "Ulysses"}'
curl 'localhost:3000/books?limit=2'
```

## handler는 함수다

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

인자는 요청에서 왼쪽부터 차례로 꺼냅니다. 맞지 않는 것이 있으면 처음 것이 답이 되고, 함수는 부르지 않습니다.

| 인자 | |
|---|---|
| `State<T>` | 애플리케이션의 자원. `Arc<T>`로 받는다 |
| `Json<T>` | 본문. 2 MiB까지. 요청이 JSON이라고 말해야 한다 |
| `Multipart<T>`, `Parts<T>` | [파일이 있는 폼](/ko/guides/uploads/). 전부, 또는 오는 대로 |
| `Path<T>` | 경로의 매개변수. 이름을 가진 struct, 순서대로의 tuple, 하나면 값 그대로 |
| `Query<T>` | query를 struct로. 여러 번 있는 이름은 목록이 된다 |
| `PageQuery<MAX>` | 목록의 한 부분을 위한 `?limit=`와 `?after=` |
| `Extension<T>` | layer가 요청에 넣은 것 |
| `Bytes`, `Body` | 무엇이든 본문. 전부, 또는 오는 대로 |
| `HeaderMap`, `Method`, `Uri` | 요청에 적힌 그대로 |
| `Cookies`, `ClientIp` | cookie와, [어디에서 왔는지](/ko/guides/signing-in/#요청이-어디에서-오는지) |

돌려주는 것이 답입니다. `Json`, `Created`, `NoContent`, `Page`, `Sse`, `Redirect`, `Html`, 글, 또는 그 가운데 둘로 만든
`Result`입니다. `Status<202, _>`는 다른 status를, `HeaderMap`과의 tuple은 header를 더합니다. `Problem`은
[RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) 형식의 오류입니다.

```json
{"title": "Not Found", "status": 404, "detail": "there is no such book"}
```

클라이언트들이 이미 다른 형식을 쓰고 있나요? 모든 경로를 감싸는 layer는 오류마다 그 `Problem`을 응답의 `extensions()`에서 찾아
다른 본문을 쓸 수 있습니다. 여러분이 만들지 않은 오류도 그렇습니다.

자기 타입도 인자와 답이 될 수 있습니다. `FromRequest`와 `Reply`를 구현하세요.

## 규칙을 따르는 값

feature `validator`를 켜면, `Json`, `Multipart`, `Path`, `Query`를 감싼 `Valid`가 같은 이름의 crate로 그 타입에 적은 규칙도 봅니다.

```rust title="examples/hello/src/main.rs" items="Book"
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Validate)]
struct Book {
    #[validate(length(min = 1, max = 200))]
    title: String,
    author: Option<String>,
}
```

규칙을 어기면 답은 422이고, 어긴 것이 모두, 어디인지와 함께 있습니다.

```json
{
  "title": "Unprocessable Entity", "status": 422, "detail": "some values do not follow the rules",
  "errors": [{"pointer": "/title", "code": "length"}]
}
```

## 목록에는 끝이 있다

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

100개보다 많이 달라고 해도 100개입니다. `next`는 여러분에게만 뜻이 있는 글입니다. 여기서는 마지막 번호이고, 그래서 그사이에 책이
더 꽂혀도 아무것도 밀리지 않습니다.

## 일어나는 대로 보내기

`Sse`는 클라이언트가 듣는 동안 이벤트를 보냅니다. 브라우저는 `EventSource`로 읽습니다.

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

이벤트마다 JSON 값이 있고, 이름과 id를 붙일 수 있습니다. `send`는 클라이언트가 앞의 것을 받아 갈 때까지 기다립니다. 클라이언트가
떠나면 블록 안의 것을 모두 버립니다. `until(stopping)`은 서버를 내릴 때 이벤트를 끝냅니다.
[돌리고 내리기](/ko/guides/running/#끝이-없는-것)를 보세요.

블록이 돌아오면 답이 끝나고, 브라우저는 다시 연결합니다. 그러니 더 올 것이 없으면 그것을 이벤트로 말하세요.

## handler의 둘레

policy는 한 묶음의 handler 둘레에서 합니다. 들여보내지 않을 수 있고, 계약에 그렇게 적힙니다.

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

`require::<User>()`는 이미 있는 policy입니다. 요청에서 `User`를 꺼낼 수 있을 때만 handler를 부릅니다. 그런 `User`와, 브라우저를 위한
애플리케이션에 필요한 policy는 [누가 묻는지](/ko/guides/signing-in/)에 있습니다. [얼마나 자주](/ko/guides/signing-in/#얼마나-자주) 요청할 수 있는지의 한도도 거기 있습니다. `TimeLimit`은
[너무 오래 걸리는 handler를 위한 것](/ko/guides/running/#시간의-한도)입니다.

압축 같은 [tower](https://docs.rs/tower-http)의 layer는 그대로 쓸 수 있습니다. layer는 경로를 모르고, 스스로 답한 것은 계약에
없습니다.

`recommended()`는 사람이 브라우저로 쓰는 애플리케이션에 있어야 할 것을 모두 둘러 줍니다. `SafeHeaders`, `OwnSite`, 그리고 30초의
`TimeLimit`입니다.

`tower-http`의 이 layer들은 한꺼번에 함께 시험합니다. 바깥에서 안으로 이 차례로 쓰세요.

| layer | 알아 둘 것 |
|---|---|
| `SetRequestIdLayer`, `TraceLayer`, `PropagateRequestIdLayer` | 404까지 모든 답에 id가 있다 |
| `CorsLayer` | 다른 host에 있는 화면을 위한 것이다. 그 host를 `OwnSite`에도 말한다. `recommended()` 대신 `OwnSite::only().and(…)`를 쓴다 |
| `CompressionLayer` | 이벤트는 건드리지 않으므로 일어나는 대로 도착한다 |
| `RequestDecompressionLayer` | 본문의 한도는 푼 뒤의 크기로 센다 |

요청은 이 차례로 지나가고, 답은 거꾸로 돌아옵니다.

1. layer. 쓴 차례대로
2. 경로 찾기
3. policy. 바깥 묶음의 것부터
4. 인자를 왼쪽부터, 그리고 handler

경로들 사이 어디에 쓰든 그 묶음의 모든 경로를 감쌉니다. 경로가 없는 요청도 가장 바깥 묶음의 layer와 policy를 지나갑니다.

`service("/files", …)`는 어떤 앞부분 아래를 모두 `ServeDir` 같은 tower의 service에 맡깁니다. 파일을 몇 사람에게만 보이려면
`require`가 있는 묶음에 넣으세요.

## 계약

`contracts()`는 경로마다 무엇을 읽고 무엇을 답하는지 말합니다. 대부분은 타입에서 나옵니다. 언제 404인지처럼 타입이 말하지 못하는
것은 `Route`에 적습니다. 자원이 없어도 되므로 시험에서 비교할 수 있습니다.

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

될 수 없는 것은 요청을 받기 전에 찾아서 panic합니다. 같은 경로에 handler가 둘이거나, 본문을 가져가는 인자가 둘이거나, 경로에 없는
이름이 `Path`에 있는 때입니다.

## 클라이언트를 위한 문서

`ranvier-openapi`는 계약으로 OpenAPI 3.1 문서를 만듭니다.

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

클라이언트가 이해할 수 없는 것이면 오류입니다. 이름이 같은 두 타입이나, `Response`를 돌려주면서 무엇이 들었는지 말하지 않는
handler가 그렇습니다. `Route::answers`로 말하거나, `internal()`인 경로라고 하세요.

문서를 파일로 두세요. 그러면 클라이언트에게 무엇이 바뀌는지 검토할 때 보입니다.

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

`UPDATE_OPENAPI=1 cargo test`가 새로 씁니다.

OpenAPI 3.1을 아는 생성기면 무엇이든 이것으로 클라이언트를 만들 수 있습니다. Ranvier는 commit마다
[Orval](https://orval.dev)과 [openapi-typescript](https://openapi-ts.dev)로 확인합니다. Orval의 클라이언트는 진짜 서버에 묻고
돌아온 것을 봅니다. 알아 둘 것이 있습니다.

- `#[serde(default)]`가 있는 필드는 요청에서 빼도 되고, 답에는 늘 있습니다. 그래서 그런 타입은 `Person`과 `PersonInput`처럼 둘이
  됩니다. `openapi-typescript`에는 `--default-non-nullable=false`를 주세요. 그러지 않으면 요청에서도 그 필드를 바랍니다.
- 2<sup>53</sup>보다 큰 수는 JavaScript에서 정확하지 않습니다. 그런 id는 글로 보내세요.
- `Sse`가 보내는 이벤트의 타입은 문서에 있지만, 본문이 그것들로 되어 있다는 말은 OpenAPI 3.1로 할 수 없습니다. `EventSource`로
  읽고, 이벤트마다 든 것에 그 타입을 쓰세요.

## 시험하기

`ask`는 연결 없이 요청에 답합니다.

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
