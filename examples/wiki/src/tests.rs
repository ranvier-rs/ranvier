use super::*;
use ranvier_http::{Body, Endpoint, Response, http};

async fn ask(at: &Endpoint, what: &str, tag: (&str, &str), text: &str) -> Response {
    let (method, path) = what.split_once(' ').unwrap();
    let request = http::Request::builder().method(method).uri(path);
    let request = request.header("content-type", "application/json");
    let request = request.header(tag.0, tag.1);
    let body = serde_json::json!({ "text": text }).to_string();
    at.ask(request.body(Body::from(body)).unwrap()).await
}

fn tag(answer: &Response) -> &str {
    answer.headers()["etag"].to_str().unwrap()
}

#[tokio::test]
async fn nobody_loses_what_they_wrote() {
    let wiki = Arc::new(Wiki::default());
    let at = routes().with_state(wiki.clone());
    let nothing = ("x-nothing", "");
    let added = ask(&at, "POST /pages", nothing, "Tea").await;
    assert_eq!(added.status(), 201);
    let first = tag(&added).to_owned();

    // Whoever has it already does not get it again.
    let known = ("if-none-match", &*first);
    assert_eq!(ask(&at, "GET /pages/1", known, "").await.status(), 304);

    // Both begin with the same page.
    let seen = ("if-match", &*first);
    let ann = ask(&at, "PUT /pages/1", seen, "Tea and milk").await;
    assert_eq!(ann.status(), 204);
    let bob = ask(&at, "PUT /pages/1", seen, "Coffee").await;
    assert_eq!(bob.status(), 412);
    let blind = ask(&at, "PUT /pages/1", nothing, "Coffee").await;
    assert_eq!(blind.status(), 428);
    assert_eq!(wiki.pages()[0].1.text, "Tea and milk");

    // Bob looks at what there is now, and decides.
    let now = ask(&at, "GET /pages/1", known, "").await;
    assert_eq!(now.status(), 200);
    assert_eq!(tag(&now), tag(&ann));
    let seen = ("if-match", tag(&now));
    let both = ask(&at, "PUT /pages/1", seen, "Tea, milk or coffee").await;
    assert_eq!(both.status(), 204);
    assert_eq!(ask(&at, "GET /pages/2", known, "").await.status(), 404);
    assert_eq!(ask(&at, "GET /pages/0", known, "").await.status(), 404);
}
