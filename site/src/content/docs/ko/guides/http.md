---
translates: 01cd4859117f2f9bb45f79517de6c5e56d20431c
title: HTTP API 만들기
description: 라우트, 추출기와 응답, 정책과 레이어, 그리고 OpenAPI 문서가 되는 계약
---

`ranvier-http`는 가벼운 HTTP 서버입니다. 워크플로 없이도 쓸 수 있고, 워크플로도 `ranvier-http` 없이 쓸 수 있습니다. 다른
서버에서도 [`Client`](/ko/start/)로 실행을 시작할 수 있습니다.

예제는 책꽂이 API입니다.

```sh
cargo run -p example-hello
curl localhost:3000/books -H 'content-type: application/json' -d '{"title": "Ulysses"}'
curl 'localhost:3000/books?limit=2'
```

## 핸들러는 함수입니다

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

인자는 모두 추출기(extractor)입니다. 요청에서 왼쪽부터 차례로 추출되고, 추출하지 못한 인자가 있으면 그 오류가 바로 응답이 됩니다.
이때 핸들러는 호출되지 않습니다.

| 인자 | 추출하는 것 |
|---|---|
| `State<T>` | 애플리케이션의 공유 상태. `Arc<T>`로 받습니다 |
| `Json<T>` | 본문. 2 MiB까지입니다. 요청의 `content-type`이 JSON이어야 합니다 |
| `Multipart<T>`, `Parts<T>` | [파일이 있는 폼](/ko/guides/uploads/). 한꺼번에 받거나, 도착하는 대로 부분마다 받습니다 |
| `Path<T>` | 경로 매개변수. 이름이 같은 필드를 가진 struct, 순서대로의 tuple, 매개변수가 하나면 그 값 자체입니다 |
| `Query<T>` | 쿼리 문자열을 struct로 받습니다. 여러 번 나오는 이름은 목록이 됩니다 |
| `PageQuery<MAX>` | 목록의 한 페이지를 위한 `?limit=`와 `?after=` |
| `Extension<T>` | 레이어가 요청에 넣어 둔 값 |
| `Bytes`, `Body` | 형식에 상관없는 본문. 한꺼번에 받거나, 도착하는 대로 받습니다 |
| `HeaderMap`, `Method`, `Uri` | 요청의 헤더, 메서드, URI |
| `Cookies`, `ClientIp` | 쿠키와 [클라이언트의 IP 주소](/ko/guides/signing-in/#프록시-뒤의-클라이언트-주소) |

반환값이 곧 응답입니다. `Json`, `Created`, `NoContent`, `Page`, `Sse`, `Redirect`, `Html`, 문자열, 또는 이 가운데 두 가지로
만든 `Result`를 반환할 수 있습니다. `Status<202, _>`로 상태 코드를 바꾸고, `HeaderMap`과 튜플로 묶으면 헤더를 더할 수
있습니다. `Problem`은 [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457) 형식의 오류입니다.

```json
{"title": "Not Found", "status": 404, "detail": "there is no such book"}
```

클라이언트가 이미 다른 오류 형식을 기대하고 있나요? 모든 라우트를 감싸는 레이어는 응답의 `extensions()`에서 오류마다 그
`Problem`을 찾아 다른 본문을 쓸 수 있습니다. 여러분의 코드가 아니라 Ranvier가 만든 오류도 마찬가지입니다.

직접 만든 타입도 추출기나 응답이 될 수 있습니다. `FromRequest`와 `Reply`를 구현하세요.

## 입력값 검증하기

`validator` feature를 켜고 `Json`, `Multipart`, `Path`, `Query`를 `Valid`로 감싸면, 그 타입에 `validator` 크레이트로 적은
규칙도 검사합니다.

```rust title="examples/hello/src/main.rs" items="Book"
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Validate)]
struct Book {
    #[validate(length(min = 1, max = 200))]
    title: String,
    author: Option<String>,
}
```

규칙을 어기면 422 응답이 반환되고, 어긴 규칙이 모두 그 위치와 함께 담깁니다.

```json
{
  "title": "Unprocessable Entity", "status": 422, "detail": "some values do not follow the rules",
  "errors": [{"pointer": "/title", "code": "length"}]
}
```

## 페이지네이션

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

100개보다 많이 요청해도 100개만 반환됩니다. `next`는 커서, 즉 여러분의 핸들러만 이해하면 되는 문자열입니다. 여기서는
마지막으로 반환한 ID를 쓰므로, 두 요청 사이에 책이 추가되어도 페이지가 밀리지 않습니다.

## 서버 전송 이벤트(SSE)

`Sse`는 클라이언트가 듣는 동안 이벤트를 보냅니다. 브라우저는 `EventSource`로 읽습니다.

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

이벤트마다 JSON 값이 있고, 이름과 ID를 붙일 수 있습니다. `send`는 클라이언트가 앞의 이벤트를 받을 때까지 기다립니다.
클라이언트의 연결이 끊기면 블록 안의 것은 모두 drop됩니다. `until(stopping)`은 서버가 종료될 때 이벤트를 끝냅니다.
[서버 실행하고 종료하기](/ko/guides/running/#스트림과-오래-걸리는-요청)를 보세요.

블록이 반환되면 응답이 끝나고 브라우저는 다시 연결합니다. 그러니 더 보낼 것이 없을 때는 그 사실을 별도의 이벤트로 알리세요.

## 정책과 레이어

정책(`policy`)은 한 그룹의 핸들러를 감쌉니다. 요청을 거부할 수 있고, 그때 반환할 수 있는 응답은 계약에 추가됩니다.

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

`require::<User>()`는 기본으로 제공되는 정책입니다. 요청에서 `User`를 추출할 수 있을 때만 핸들러를 호출합니다. 그런 `User`를
만드는 방법과 브라우저 애플리케이션에 필요한 정책, 그리고 [요청 빈도 제한](/ko/guides/signing-in/#요청-횟수-제한)은
[인증과 인가](/ko/guides/signing-in/)에 있습니다. `TimeLimit`은 [오래 걸리는 핸들러의 타임아웃](/ko/guides/running/#요청-타임아웃)을
정합니다.

압축 같은 [tower](https://docs.rs/tower-http)의 레이어는 그대로 쓸 수 있습니다. 레이어는 라우트를 모르므로, 레이어가 직접 만든
응답은 계약에 들어가지 않습니다.

`recommended()`는 브라우저 애플리케이션에 있어야 할 정책으로 전체를 감쌉니다. `SafeHeaders`, `OwnSite`, 그리고 30초의
`TimeLimit`입니다.

아래 `tower-http` 레이어들은 `recommended()`와 함께 한 스택에 쌓아 테스트합니다. 바깥쪽부터 안쪽으로 이 순서대로 추가하세요.

| 레이어 | 알아 둘 것 |
|---|---|
| `SetRequestIdLayer`, `TraceLayer`, `PropagateRequestIdLayer` | 404를 포함한 모든 응답에 요청 ID가 붙습니다 |
| `CorsLayer` | 다른 오리진의 페이지를 위한 것입니다. 그 오리진을 `OwnSite`에도 허용하세요. `recommended()` 대신 `OwnSite::only().and(…)`를 씁니다 |
| `CompressionLayer` | 서버 전송 이벤트는 압축하지 않으므로 이벤트가 일어나는 대로 도착합니다 |
| `RequestDecompressionLayer` | 본문 크기 제한은 압축을 푼 뒤의 크기에 적용됩니다 |

요청은 다음 순서로 지나가고, 응답은 거꾸로 돌아옵니다.

1. 레이어(추가한 순서대로)
2. 라우트 찾기
3. 정책(바깥 그룹의 것부터)
4. 왼쪽부터 추출기, 그리고 핸들러

레이어와 정책은 체인의 어디에 쓰든 그 그룹의 모든 라우트에 적용됩니다. 맞는 라우트가 없는 요청도 가장 바깥 그룹의 레이어와
정책을 지나갑니다.

`service("/files", …)`는 경로 접두사 아래의 요청을 모두 `ServeDir` 같은 tower 서비스에 넘깁니다. 파일을 일부 사용자에게만
제공하려면 `require` 정책이 있는 그룹에 넣으세요.

## 계약

`contracts()`는 라우트마다 무엇을 읽고 어떤 응답을 반환할 수 있는지 알려 줍니다. 대부분은 타입에서 나옵니다. 언제 404를
반환하는지처럼 타입으로 표현할 수 없는 것은 `Route`에 적습니다. 계약을 만들 때 애플리케이션 상태가 필요 없으므로 테스트에서
비교할 수 있습니다.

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

동작할 수 없는 라우트가 있으면 서버는 요청을 받기 전에 panic합니다. 같은 경로에 핸들러가 둘이거나, 본문을 읽는 추출기가
둘이거나, 경로에 없는 이름이 `Path`의 필드에 있는 경우입니다.

## 클라이언트를 위한 문서

`ranvier-openapi`는 계약으로 OpenAPI 3.1 문서를 만듭니다.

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

클라이언트가 이해할 수 없는 내용이 있으면 문서를 만들 때 오류가 납니다. 예를 들어 이름이 같은 두 타입이 있거나, 핸들러가
`Response`를 그대로 반환하면서 무엇이 담기는지 밝히지 않은 경우입니다. `Route::answers`로 밝히거나, 그 라우트를 `internal()`로
표시해 문서에서 빼세요.

문서를 파일로 커밋해 두세요. 그러면 코드 리뷰에서 클라이언트에게 무엇이 바뀌는지 보입니다.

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

`UPDATE_OPENAPI=1 cargo test`를 실행하면 파일을 새로 씁니다.

OpenAPI 3.1을 지원하는 생성기라면 무엇이든 이 문서로 클라이언트를 만들 수 있습니다. Ranvier는 커밋마다
[Orval](https://orval.dev)과 [openapi-typescript](https://openapi-ts.dev)로 테스트합니다. Orval로 생성한 클라이언트는 실제
서버에 요청을 보내고 응답을 확인합니다. 알아 둘 것이 세 가지 있습니다.

- `#[serde(default)]`가 있는 필드는 요청에서는 빼도 되고, 응답에는 항상 들어 있습니다. 그래서 그런 타입은 문서에 `Person`과
  `PersonInput`처럼 두 번 나옵니다. `openapi-typescript`에는 `--default-non-nullable=false`를 지정하세요. 그러지 않으면 요청에서도
  그 필드가 필수가 됩니다.
- JavaScript는 2<sup>53</sup>보다 큰 정수를 정확하게 표현하지 못합니다. 그런 ID는 문자열로 보내세요.
- 문서에는 `Sse` 이벤트의 타입이 있지만, 본문이 그 이벤트의 스트림이라는 것은 OpenAPI 3.1로 표현할 수 없습니다. 이벤트는
  `EventSource`로 읽고, 각 이벤트의 데이터에 그 타입을 쓰세요.

## 라우트 테스트하기

`Endpoint::ask`는 네트워크 연결 없이 메모리 안에서 요청을 처리합니다.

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
