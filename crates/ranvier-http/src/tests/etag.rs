//! Which state somebody has seen.

use super::*;
use http::HeaderMap;
use std::sync::Mutex;

/// A name with a version, that is changed only by whoever has seen the last one.
type Name = Mutex<(u32, String)>;

async fn show(State(name): State<Name>) -> (ETag, String) {
    let name = name.lock().unwrap().clone();
    (ETag::of(name.0), name.1)
}

async fn rename(
    State(name): State<Name>,
    seen: IfMatch,
    Json(new): Json<String>,
) -> Result<(ETag, NoContent), Problem> {
    let mut name = name.lock().unwrap();
    seen.is(&ETag::of(name.0))?;
    *name = (name.0 + 1, new);
    Ok((ETag::of(name.0), NoContent))
}

fn routes() -> Routes<Name> {
    Routes::new().get("/", show).put("/", rename)
}

async fn send(at: &Endpoint, method: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let mut request = http::Request::builder().method(method).uri("/");
    request = request.header("content-type", "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    at.ask(request.body(Body::from(format!("{body:?}"))).unwrap())
        .await
}

fn endpoint() -> Endpoint {
    routes().with_state(Arc::new(Mutex::new((3, "Ann".to_owned()))))
}

#[tokio::test]
async fn htt_046_what_the_client_has_already() {
    let at = endpoint();
    let answer = send(&at, "GET", &[], "").await;
    assert_eq!(answer.status(), 200);
    assert_eq!(answer.headers()["etag"], "\"3\"");
    assert_eq!(answer.headers()["cache-control"], "private, no-cache");
    for (known, status) in [
        ("\"3\"", 304),
        ("W/\"3\"", 304),
        ("*", 304),
        ("\"1\", \"a,b\",W/\"3\"", 304),
        ("\"4\"", 200),
        ("\"a,3\"", 200),
        ("3", 200),
        ("\"3", 200),
        ("", 200),
    ] {
        for method in ["GET", "HEAD"] {
            let mut answer = send(&at, method, &[("if-none-match", known)], "").await;
            assert_eq!(answer.status(), status, "{known}");
            assert_eq!(answer.headers()["etag"], "\"3\"");
            let has_type = answer.headers().contains_key("content-type");
            assert_eq!(has_type, status == 200);
            let body = answer.body_mut().read(100).await.unwrap();
            assert_eq!(body.is_empty(), status == 304);
        }
    }
    // It is for asking only.
    let headers = [("if-none-match", "*"), ("if-match", "*")];
    assert_eq!(send(&at, "PUT", &headers, "Bob").await.status(), 204);

    // An error is no state, and who wants something else for caches can say so.
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/error", async || {
                (ETag::of(1), Err::<NoContent, _>(Problem::new(404, "?")))
            })
            .get("/", async || {
                let mut headers = HeaderMap::new();
                headers.insert("cache-control", "max-age=60".parse().unwrap());
                (ETag::of(1), (headers, "for a while"))
            }),
    );
    let error = answer_of(&endpoint, "/error").await;
    assert!(!error.headers().contains_key("etag"));
    let kept = answer_of(&endpoint, "/").await;
    assert_eq!(kept.headers()["cache-control"], "max-age=60");
}

async fn answer_of(endpoint: &Endpoint, path: &str) -> Response {
    answer(endpoint, "GET", path).await
}

#[tokio::test]
async fn htt_047_what_somebody_else_has_changed() {
    let at = endpoint();
    let put = async |seen: &str, name: &str| {
        let answer = send(&at, "PUT", &[("if-match", seen)], name).await;
        let tag = answer.headers().get("etag").cloned();
        (answer.status().as_u16(), tag)
    };
    assert_eq!(send(&at, "PUT", &[], "Bob").await.status(), 428);
    assert_eq!(put("", "Bob").await, (428, None));
    assert_eq!(put("3", "Bob").await, (400, None));
    // Both have seen the third one.
    let four = Some("\"4\"".parse().unwrap());
    assert_eq!(put("\"3\"", "Bob").await, (204, four));
    assert_eq!(put("\"3\"", "Eve").await, (412, None));
    // A proxy has made it a weak one.
    assert_eq!(put("W/\"4\"", "Eve").await.0, 204);
    assert_eq!(put("\"1\", \"5\"", "Kim").await.0, 204);
    assert_eq!(put("*", "Lee").await.0, 204);
    assert_eq!(text(&at, "GET", "/").await, "Lee");
}

#[test]
fn htt_047_the_version_that_was_seen() {
    let seen = |line: &str| {
        let mut request = http::Request::new(Body::empty());
        let line = line.parse().unwrap();
        request.headers_mut().insert("if-match", line);
        let state = Arc::new(());
        let seen = IfMatch::from_request(&mut request, &state);
        futures_util::FutureExt::now_or_never(seen)
            .unwrap()
            .unwrap()
    };
    let status = |problem: Problem| problem.into_response().status().as_u16();
    assert_eq!(seen("\"7\"").version::<i64>().unwrap(), 7);
    assert_eq!(status(seen("\"x\"").version::<i64>().unwrap_err()), 412);
    assert_eq!(status(seen("*").version::<i64>().unwrap_err()), 400);
    let two = seen("\"1\", \"2\"");
    assert_eq!(status(two.version::<i64>().unwrap_err()), 400);
    // Whatever a version is written as comes back.
    for version in ["2026-12-30 12:00:00 +09", "\"%22\"", "바다", ""] {
        let tag = ETag::of(version);
        let answer = (tag.clone(), "").into_response();
        let line = answer.headers()["etag"].to_str().unwrap();
        assert_eq!(seen(line).version::<String>().unwrap(), version);
        assert!(seen(line).is(&tag).is_ok());
    }
    let [one, same, other] = [[1, 2], [1, 2], [2, 1]].map(|value| ETag::of_value(&value));
    // Each map has another order.
    let map = || {
        let map: std::collections::HashMap<_, _> = (0..20).map(|it| (it.to_string(), it)).collect();
        ETag::of_value(&map)
    };
    assert_eq!(map(), map());
    assert_eq!(one, same);
    assert_ne!(one, other);
}

struct Headers;

impl FromRequest<()> for Headers {
    fn describe(contract: &mut Contract) {
        contract.headers.push(Header::new(
            http::HeaderName::from_static("x-shop"),
            "whose",
        ));
    }

    async fn from_request(_: &mut Request, _: &Arc<()>) -> Result<Self, Response> {
        Ok(Self)
    }
}

#[test]
fn htt_046_the_contract_says_it() {
    let contracts = routes().contracts();
    let statuses = |contract: &Contract| {
        let statuses = contract.answers.iter().filter_map(|it| it.status);
        let mut statuses: Vec<_> = statuses.map(|it| it.as_u16()).collect();
        statuses.sort_unstable();
        statuses
    };
    let names = |headers: &[Header]| {
        let headers = headers.iter().map(|it| (it.name.to_string(), it.required));
        headers.collect::<Vec<_>>()
    };
    let one = |name: &str, required| vec![(name.to_owned(), required)];
    let [get, put] = &contracts[..] else {
        panic!("{contracts:?}")
    };
    assert_eq!(statuses(get), [200, 304]);
    assert_eq!(names(&get.headers), one("if-none-match", false));
    for answer in &get.answers {
        assert_eq!(names(&answer.headers), one("etag", true));
    }
    assert_eq!(names(&put.headers), one("if-match", true));
    // Next to one that the handler takes itself, and once if it takes this one.
    let state = async |_: Headers| (ETag::of(1), Json(1));
    let get = Routes::<()>::new().get("/", state).contracts().remove(0);
    let both = [
        ("x-shop".to_owned(), false),
        ("if-none-match".to_owned(), false),
    ];
    assert_eq!(names(&get.headers), both);
    let expected = [204, 400, 408, 412, 413, 415, 428];
    assert!(statuses(put).iter().all(|it| expected.contains(it)));
    assert!(
        [204, 400, 412, 428]
            .iter()
            .all(|it| statuses(put).contains(it))
    );
}
