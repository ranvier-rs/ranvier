#[cfg(feature = "bearer")]
mod bearer;
mod borrowed;
mod etag;
mod form;
mod hostile;
mod life;
mod once;
mod rate;
mod routes;
mod safe;
#[cfg(feature = "tls")]
mod secure;
#[cfg(feature = "websocket")]
mod socket;
mod types;
#[cfg(feature = "validator")]
mod valid;

use crate::client_ip::{Peer, Proxies};
use crate::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

#[derive(Default)]
struct App {
    calls: AtomicU32,
    begun: Notify,
}

#[derive(Serialize, Deserialize, JsonSchema)]
struct Point {
    x: u32,
}

struct User(String);
impl FromRequest<App> for User {
    fn describe(contract: &mut Contract) {
        contract.refuses(401, "nobody has said who asks");
    }

    async fn from_request(request: &mut Request, _: &Arc<App>) -> Result<Self, Response> {
        let name = request.headers().get("x-user");
        name.and_then(|name| name.to_str().ok())
            .map(|name| Self(name.to_owned()))
            .ok_or_else(|| Problem::new(401, "who are you?").into_response())
    }
}

async fn double(
    User(name): User,
    State(app): State<App>,
    Json(point): Json<Point>,
) -> Result<Json<Point>, Problem> {
    app.calls.fetch_add(1, Ordering::SeqCst);
    if name == "guest" {
        return Err(Problem::new(403, "not for guests"));
    }
    Ok(Json(Point { x: point.x * 2 }))
}
async fn hello() -> Json<&'static str> {
    Json("hello")
}
async fn slow(State(app): State<App>) -> Json<&'static str> {
    app.begun.notify_one();
    tokio::time::sleep(Duration::from_millis(300)).await;
    Json("at last")
}
async fn never(State(app): State<App>) -> Json<()> {
    app.begun.notify_one();
    std::future::pending().await
}
async fn breaks() -> Json<()> {
    panic!("a secret")
}
async fn unwritable() -> Json<std::collections::BTreeMap<(u8, u8), u8>> {
    Json([((1, 2), 3)].into())
}

struct Running {
    address: SocketAddr,
    app: Arc<App>,
    stop: Arc<Notify>,
    server: JoinHandle<std::io::Result<()>>,
}

fn serve(finish_within: Duration) -> Running {
    let routes = Routes::new()
        .get("/hello", hello)
        .post("/hello", hello)
        .post("/double", double)
        .get("/slow", slow)
        .get("/never", never)
        .get("/panics", breaks)
        .get("/unwritable", unwritable);
    let app = Arc::new(App::default());
    let server = Server::bind(([127, 0, 0, 1], 0), routes.with_state(app.clone())).unwrap();
    let (address, stop) = (server.address(), Arc::new(Notify::new()));
    let stopped = stop.clone();
    let run = server
        .finish_within(finish_within)
        .run(async move { stopped.notified().await });
    Running {
        address,
        app,
        stop,
        server: tokio::spawn(run),
    }
}

/// Sends a text, and reads until the server ends the connection.
async fn send(address: SocketAddr, text: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(text.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    // It may be cut while the rest of a large body is on its way.
    _ = stream.read_to_end(&mut answer).await;
    String::from_utf8(answer).unwrap()
}

async fn ask(address: SocketAddr, line: &str, headers: &str, body: &str) -> String {
    let length = body.len();
    let text = format!(
        "{line} HTTP/1.1\r\nhost: here\r\nconnection: close\r\ncontent-length: {length}\r\n{headers}\r\n{body}"
    );
    send(address, &text).await
}

/// Without a connection.
async fn answer(endpoint: &Endpoint, method: &str, path: &str) -> Response {
    let request = http::Request::builder().method(method).uri(path);
    endpoint.ask(request.body(Body::empty()).unwrap()).await
}

async fn text(endpoint: &Endpoint, method: &str, path: &str) -> String {
    let mut answer = answer(endpoint, method, path).await;
    let body = answer.body_mut().read(10_000).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

/// What a panic says.
fn panics<T>(run: impl FnOnce() -> T) -> String {
    let run = std::panic::AssertUnwindSafe(|| drop(run()));
    let panic = std::panic::catch_unwind(run).unwrap_err();
    *panic.downcast::<String>().unwrap()
}

const JSON: &str = "x-user: ann\r\ncontent-type: application/json\r\n";
const MINUTE: Duration = Duration::from_secs(60);

#[tokio::test]
async fn htt_001_a_handler_is_a_function() {
    let running = serve(MINUTE);
    let post = |headers| ask(running.address, "POST /double", headers, r#"{"x":21}"#);
    let answer = post(JSON).await;
    assert!(answer.starts_with("HTTP/1.1 200 OK\r\n"), "{answer}");
    assert!(answer.contains("content-type: application/json\r\n"));
    assert!(answer.ends_with(r#"{"x":42}"#), "{answer}");

    let answer = post("x-user: guest\r\ncontent-type: application/json\r\n").await;
    assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
    // The first argument that is missing is the answer.
    let answer = post("").await;
    assert!(answer.starts_with("HTTP/1.1 401 "), "{answer}");
    assert_eq!(running.app.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn htt_002_what_has_no_handler() {
    let running = serve(MINUTE);
    let ask = |line| ask(running.address, line, "", "");
    assert!(ask("GET /nothing").await.starts_with("HTTP/1.1 404 "));
    assert!(ask("GET /hello/").await.starts_with("HTTP/1.1 404 "));
    let answer = ask("DELETE /hello").await;
    assert!(answer.starts_with("HTTP/1.1 405 "), "{answer}");
    assert!(answer.contains("allow: GET, HEAD, POST\r\n"), "{answer}");
    let answer = ask("HEAD /hello").await;
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
    assert!(answer.contains("content-length: 7\r\n"), "{answer}");
    assert!(answer.ends_with("\r\n\r\n"), "{answer}");
    assert!(ask("HEAD /double").await.starts_with("HTTP/1.1 405 "));
    assert!(ask("GET /hello?x=1").await.ends_with(r#""hello""#));
}

#[tokio::test]
async fn htt_003_what_is_read_as_json() {
    let running = serve(MINUTE);
    let post = |headers, body| ask(running.address, "POST /double", headers, body);
    let text = "x-user: ann\r\ncontent-type: text/plain\r\n";
    let answer = post(text, r#"{"x":21}"#).await;
    assert!(answer.starts_with("HTTP/1.1 415 "), "{answer}");
    let answer = post("x-user: ann\r\n", r#"{"x":21}"#).await;
    assert!(answer.starts_with("HTTP/1.1 415 "), "{answer}");
    for body in ["", "{", r#"{"x":-1}"#, r#"{"y":1}"#] {
        let answer = post(JSON, body).await;
        assert!(answer.starts_with("HTTP/1.1 400 "), "{answer}");
    }

    // The largest there may be, and one more: with the length and without.
    let of = |length: usize| format!(r#"{{"x":1{}}}"#, " ".repeat(length - 7));
    let answer = post(JSON, &of(2 << 20)).await;
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
    let head = "POST /double HTTP/1.1\r\nhost: here\r\nconnection: close\r\n";
    let large = (2 << 20) + 1;
    let announced = format!("{head}{JSON}content-length: {large}\r\n\r\n");
    let answer = send(running.address, &announced).await;
    assert!(answer.starts_with("HTTP/1.1 413 "), "{answer}");
    let chunked = |body: String| {
        let length = body.len();
        format!("{head}{JSON}transfer-encoding: chunked\r\n\r\n{length:x}\r\n{body}\r\n0\r\n\r\n")
    };
    let answer = send(running.address, &chunked(of(large - 1))).await;
    assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
    let answer = send(running.address, &chunked(of(large))).await;
    assert!(answer.starts_with("HTTP/1.1 413 "), "{answer}");
    assert_eq!(running.app.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn htt_004_two_routes_for_one_request() {
    let one = || Routes::<()>::new().get("/a/{id}", hello);
    assert_eq!(
        panics(move || one().get("/a/{id}", hello)),
        "GET /a/{id} has two handlers"
    );
    assert!(panics(move || one().get("/a/{name}", hello)).contains("cannot be used"));
    assert_eq!(
        panics(|| Routes::<()>::new().get("a", hello)),
        r#"the path "a" has no / at its beginning"#
    );
    let both = one().post("/a/{id}", hello).get("/b", hello);
    assert_eq!(format!("{both:?}"), "{GET /a/{id}, POST /a/{id}, GET /b}");
}

#[tokio::test]
async fn htt_005_an_error_is_a_problem() {
    let running = serve(MINUTE);
    let answer = ask(running.address, "GET /nothing", "", "").await;
    assert!(answer.contains("content-type: application/problem+json\r\n"));
    let body = r#"{"title":"Not Found","status":404,"detail":"there is nothing here"}"#;
    assert!(answer.ends_with(body), "{answer}");
    let answer = ask(running.address, "GET /unwritable", "", "").await;
    assert!(answer.starts_with("HTTP/1.1 500 "), "{answer}");
    assert!(answer.ends_with(r#""the response could not be written"}"#));
    assert_eq!(Problem::new(409, "").status(), 409);
    for status in [0, 200, 399, 600] {
        assert!(std::panic::catch_unwind(|| Problem::new(status, "")).is_err());
    }
}

#[tokio::test]
async fn htt_006_the_end_of_a_server() {
    let running = serve(MINUTE);
    // One that waits for its next request does not hold the server up.
    let idle = TcpStream::connect(running.address).await.unwrap();
    let get = "GET /slow HTTP/1.1\r\nhost: here\r\n\r\n";
    let answer = tokio::spawn(send(running.address, get));
    running.app.begun.notified().await;
    let since = Instant::now();
    running.stop.notify_one();
    let answer = answer.await.unwrap();
    assert!(answer.ends_with(r#""at last""#), "{answer}");
    running.server.await.unwrap().unwrap();
    assert!(since.elapsed() < Duration::from_secs(10));
    assert!(TcpStream::connect(running.address).await.is_err());
    drop(idle);

    let running = serve(Duration::from_millis(100));
    let answer = tokio::spawn(ask(running.address, "GET /never", "", ""));
    running.app.begun.notified().await;
    let since = Instant::now();
    running.stop.notify_one();
    running.server.await.unwrap().unwrap();
    assert!(since.elapsed() >= Duration::from_millis(100));
    assert!(since.elapsed() < Duration::from_secs(10));
    assert_eq!(answer.await.unwrap(), "");
}

#[tokio::test]
async fn htt_006_an_address_that_is_in_use() {
    let running = serve(MINUTE);
    let again = Server::bind(running.address, Routes::new());
    assert!(again.is_err());
}

#[tokio::test]
async fn htt_004_a_name_that_is_written_out_comes_first() {
    async fn any() -> Json<&'static str> {
        Json("any")
    }
    for new_first in [true, false] {
        let routes = Routes::new();
        let routes = if new_first {
            routes.get("/a/new", hello).get("/a/{id}", any)
        } else {
            routes.get("/a/{id}", any).get("/a/new", hello)
        };
        let endpoint = Endpoint::from(routes);
        for (path, body) in [("/a/new", "\"hello\""), ("/a/newer", "\"any\"")] {
            assert_eq!(text(&endpoint, "GET", path).await, body);
        }
    }
}

#[tokio::test]
async fn htt_007_a_handler_that_panics() {
    let running = serve(MINUTE);
    let text = "GET /panics HTTP/1.1\r\nhost: here\r\n\r\n\
        GET /hello HTTP/1.1\r\nhost: here\r\nconnection: close\r\n\r\n";
    let answers = send(running.address, text).await;
    assert!(answers.starts_with("HTTP/1.1 500 "), "{answers}");
    assert!(!answers.contains("secret"));
    assert!(answers.ends_with("\"hello\""), "the next one: {answers}");
}

#[tokio::test]
async fn htt_008_a_body_that_does_not_come() {
    let running = serve(MINUTE);
    let mut stream = TcpStream::connect(running.address).await.unwrap();
    let head = format!("POST /double HTTP/1.1\r\nhost: here\r\ncontent-length: 9\r\n{JSON}\r\n{{");
    stream.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Nothing else happens, so that the time goes on by itself.
    tokio::time::pause();
    let mut answer = [0; 12];
    stream.read_exact(&mut answer).await.unwrap();
    assert_eq!(&answer, b"HTTP/1.1 408");
}
