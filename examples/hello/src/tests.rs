use super::*;
use http_body_util::BodyExt;
use ranvier_http::{Body, Endpoint, http};
use serde::de::DeserializeOwned;

/// Sends a request without a network connection.
async fn ask(endpoint: &Endpoint, method: &str, path: &str, body: &str) -> Response {
    let request = http::Request::builder().method(method).uri(path);
    let request = request.header("content-type", "application/json");
    let body = Body::from(body.to_owned());
    endpoint.ask(request.body(body).unwrap()).await
}

async fn read<T: DeserializeOwned>(mut answer: Response) -> T {
    let body = answer.body_mut().read(100_000).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn books_come_and_go() {
    let endpoint = routes().with_state(Arc::default());
    let books = [
        r#"{"title": "Ulysses", "author": "Joyce"}"#,
        r#"{"title": "Beowulf"}"#,
        r#"{"title": "Dubliners", "author": "Joyce"}"#,
    ];
    for (book, at) in books.iter().zip(["/books/1", "/books/2", "/books/3"]) {
        let placed = ask(&endpoint, "POST", "/books", book).await;
        assert_eq!(placed.status(), 201);
        assert_eq!(placed.headers()["location"], at);
        let shown = ask(&endpoint, "GET", at, "").await;
        let expected: Book = serde_json::from_str(book).unwrap();
        assert_eq!(read::<Book>(shown).await, expected);
    }

    let page = ask(&endpoint, "GET", "/books?limit=1&author=Joyce", "").await;
    let page: serde_json::Value = read(page).await;
    assert_eq!(page["items"][0]["title"], "Ulysses");
    let after = page["next"].as_str().unwrap();
    let rest = format!("/books?author=Joyce&after={after}");
    let rest: serde_json::Value = read(ask(&endpoint, "GET", &rest, "").await).await;
    assert_eq!(rest["items"][0]["title"], "Dubliners");
    assert!(rest["next"].is_null());

    let gone = ask(&endpoint, "DELETE", "/books/2", "").await;
    assert_eq!(gone.status(), 204);
    for method in ["GET", "DELETE"] {
        let missing = ask(&endpoint, method, "/books/2", "").await;
        assert_eq!(missing.status(), 404);
    }
}

#[tokio::test]
async fn news_come_as_they_happen() {
    let endpoint = routes().with_state(Arc::default());
    let mut news = ask(&endpoint, "GET", "/books/news", "").await;
    assert_eq!(news.headers()["content-type"], "text/event-stream");
    ask(&endpoint, "POST", "/books", r#"{"title": "Beowulf"}"#).await;
    let next = news.body_mut().frame().await.unwrap().unwrap();
    let expected = "data: {\"id\":1,\"title\":\"Beowulf\",\"author\":null}\n\n";
    assert_eq!(next.into_data().unwrap(), expected);
}

#[tokio::test]
async fn a_book_has_a_title() {
    let endpoint = routes().with_state(Arc::default());
    let refused = ask(&endpoint, "POST", "/books", r#"{"title": ""}"#).await;
    assert_eq!(refused.status(), 422);
    let refused: serde_json::Value = read(refused).await;
    assert_eq!(refused["errors"][0]["pointer"], "/title");
}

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

#[tokio::test]
async fn the_document_is_served() {
    let endpoint = all().unwrap().with_state(Arc::default());
    let served = ask(&endpoint, "GET", "/openapi.json", "").await;
    let served: serde_json::Value = read(served).await;
    assert_eq!(served, *document().unwrap().value());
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
