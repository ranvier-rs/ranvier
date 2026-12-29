//! The layers of `tower-http` that an application is likely to have, all at once.
#![allow(clippy::unwrap_used)]

use ranvier_http::{Body, Endpoint};
use ranvier_http::{
    BodyLimit, Event, Html, Json, OwnSite, Problem, Response, Routes, SafeHeaders, Sse, TimeLimit,
    http,
};
use std::io::Read as _;
use std::time::Duration;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::decompression::RequestDecompressionLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

const APP: &str = "https://app.example.com";

async fn page() -> Html<String> {
    Html("<p>hello</p>".repeat(1000))
}

async fn echo(Json(text): Json<String>) -> Json<usize> {
    Json(text.len())
}

async fn events() -> Sse<String> {
    Sse::new(async |events| events.send(Event::new("x".repeat(5000))).await)
}

async fn never() -> Json<()> {
    std::future::pending().await
}

async fn broken() -> Result<Json<()>, Problem> {
    panic!("a secret")
}

fn app() -> Endpoint {
    let origin = http::HeaderValue::from_static(APP);
    let cors = CorsLayer::new()
        .allow_origin(origin)
        .allow_methods([http::Method::GET, http::Method::POST])
        .allow_headers([http::header::CONTENT_TYPE]);
    let routes = Routes::<()>::new()
        .get("/", page)
        .post("/echo", echo)
        .get("/events", events)
        .get("/never", never)
        .get("/broken", broken)
        .service("/files", ServeDir::new(env!("CARGO_MANIFEST_DIR")))
        // As in `recommended`, but for an application whose pages are elsewhere.
        .policy(SafeHeaders::new())
        .policy(OwnSite::only().and(APP))
        .policy(TimeLimit(Duration::from_secs(30)))
        .policy(BodyLimit(10_000))
        // From the outside to the inside.
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
        .layer(TraceLayer::new_for_http())
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(cors)
        .layer(CompressionLayer::new())
        .layer(RequestDecompressionLayer::new());
    Endpoint::from(routes)
}

async fn ask(what: &str, headers: &[(&str, &str)], body: Vec<u8>) -> Response {
    let (method, path) = what.split_once(' ').unwrap();
    let mut request = http::Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    app().ask(request.body(Body::from(body)).unwrap()).await
}

fn has(answer: &Response, name: &str) -> bool {
    answer.headers().contains_key(name)
}

fn packed(text: &str) -> Vec<u8> {
    let mut packed = Vec::new();
    let level = flate2::Compression::default();
    let mut encoder = flate2::read::GzEncoder::new(text.as_bytes(), level);
    encoder.read_to_end(&mut packed).unwrap();
    packed
}

const GZIP: (&str, &str) = ("accept-encoding", "gzip");
const JSON: (&str, &str) = ("content-type", "application/json");
const PACKED: (&str, &str) = ("content-encoding", "gzip");

#[tokio::test(start_paused = true)]
async fn htt_035_every_answer_has_what_it_should() {
    for (what, status) in [
        ("GET /", 200),
        ("GET /none", 404),
        ("DELETE /", 405),
        ("POST /echo", 415),
        ("GET /never", 503),
        ("GET /broken", 500),
        ("GET /files/Cargo.toml", 200),
        ("GET /files/none", 404),
    ] {
        let answer = ask(what, &[("origin", APP)], Vec::new()).await;
        assert_eq!(answer.status(), status, "{what}");
        for name in [
            "x-request-id",
            "x-frame-options",
            "content-security-policy",
            "access-control-allow-origin",
        ] {
            assert!(has(&answer, name), "{what} {name}");
        }
    }
    let own = ask("GET /none", &[("x-request-id", "mine")], Vec::new()).await;
    assert_eq!(own.headers()["x-request-id"], "mine");
}

#[tokio::test]
async fn htt_035_other_sites() {
    let elsewhere = ("sec-fetch-site", "cross-site");
    let asks = [
        ("origin", APP),
        ("access-control-request-method", "POST"),
        ("access-control-request-headers", "content-type"),
        elsewhere,
    ];
    let before = ask("OPTIONS /echo", &asks, Vec::new()).await;
    assert_eq!(before.status(), 200);
    assert_eq!(before.headers()["access-control-allow-origin"], APP);
    for (origin, status) in [(APP, 200), ("https://evil.example", 403)] {
        let headers = [("origin", origin), elsewhere, JSON];
        let answer = ask("POST /echo", &headers, b"\"four\"".to_vec()).await;
        assert_eq!(answer.status(), status);
    }
}

#[tokio::test]
async fn htt_035_what_is_compressed() {
    let mut answer = ask("GET /", &[GZIP], Vec::new()).await;
    assert_eq!(answer.headers()["content-encoding"], "gzip");
    let body = answer.body_mut().read(10_000).await.unwrap();
    let mut text = String::new();
    let mut decoder = flate2::read::GzDecoder::new(&*body);
    decoder.read_to_string(&mut text).unwrap();
    assert_eq!(text.len(), 12_000);

    // Events have to arrive when they happen.
    let mut events = ask("GET /events", &[GZIP], Vec::new()).await;
    assert!(!has(&events, "content-encoding"));
    let events = events.body_mut().read(10_000).await.unwrap();
    assert!(events.starts_with(b"data: \"xxx"));

    // The limit is for what comes out, however small it was packed.
    for (length, status) in [(5000, 200), (50_000, 413)] {
        let body = packed(&format!("\"{}\"", "x".repeat(length)));
        assert!(body.len() < 1000);
        let answer = ask("POST /echo", &[JSON, PACKED], body).await;
        assert_eq!(answer.status(), status, "{length}");
    }
}

#[tokio::test(start_paused = true)]
async fn htt_035_what_is_recommended() {
    let routes = Routes::<()>::new().post("/echo", echo).get("/never", never);
    let routes = routes.recommended();
    let answers = routes.contracts()[0].answers.clone();
    let statuses = answers.iter().filter_map(|it| it.status);
    let statuses: Vec<_> = statuses.map(|it| it.as_u16()).collect();
    assert!(statuses.contains(&403) && statuses.contains(&503));
    let app = Endpoint::from(routes);
    for (what, status) in [
        ("POST /echo", 403),
        ("POST /none", 403),
        ("GET /never", 503),
    ] {
        let (method, path) = what.split_once(' ').unwrap();
        let request = http::Request::builder().method(method).uri(path);
        let request = request.header("sec-fetch-site", "cross-site");
        let answer = app.ask(request.body(Body::empty()).unwrap()).await;
        assert_eq!(answer.status(), status, "{what}");
        assert!(has(&answer, "x-frame-options"));
    }
}
