//! Requests that come twice.

use super::*;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use tokio::sync::Semaphore;

struct Named(String);
impl FromRequest<Desk> for Named {
    fn describe(contract: &mut Contract) {
        contract.refuses(401, "who?");
    }

    async fn from_request(request: &mut Request, _: &Arc<Desk>) -> Result<Self, Response> {
        let name = request.headers().get("x-user").cloned();
        let name = name.ok_or_else(|| Problem::new(401, "who?").into_response())?;
        Ok(Self(name.to_str().unwrap().to_owned()))
    }
}

struct Desk {
    calls: AtomicU32,
    /// How many may be answered.
    open: Semaphore,
}

impl Default for Desk {
    fn default() -> Self {
        Self {
            calls: AtomicU32::new(0),
            open: Semaphore::new(1000),
        }
    }
}

async fn write(State(desk): State<Desk>, body: bytes::Bytes) -> Result<Response, Problem> {
    let call = desk.calls.fetch_add(1, Ordering::SeqCst) + 1;
    desk.open.acquire().await.unwrap().forget();
    match &*body {
        b"refuse" => return Err(Problem::new(409, "not now")),
        b"break" => panic!("a bug"),
        _ => {}
    }
    let answer = match &*body {
        b"large" => vec![b'x'; (1 << 20) + 1],
        b"full" => vec![b'x'; 1 << 20],
        _ => format!("{call} {}", String::from_utf8_lossy(&body)).into_bytes(),
    };
    let mut answer = Response::new(Body::from(answer));
    *answer.status_mut() = http::StatusCode::ACCEPTED;
    let headers = answer.headers_mut();
    headers.insert("x-own", http::HeaderValue::from_static("own"));
    headers.insert("set-cookie", http::HeaderValue::from_static("a=1"));
    Ok(answer)
}

fn routes<M: IdempotencyStore>(store: M) -> Routes<Desk> {
    let once = Idempotency::by(|user: &Named| user.0.clone(), store);
    Routes::new()
        .on(
            http::Method::POST,
            Route::new("/a").answers(Answer::new(202, "written")),
            write,
        )
        .on(
            http::Method::POST,
            Route::new("/b").answers(Answer::new(202, "written")),
            write,
        )
        .get("/a", hello)
        .on(
            http::Method::PUT,
            Route::new("/a").answers(Answer::new(202, "written")),
            write,
        )
        .policy(once.longest(MINUTE).keep(10 * MINUTE))
}

fn asked(what: &str, user: &str, key: &str, body: &str) -> Request {
    let (method, path) = what.split_once(' ').unwrap();
    let request = http::Request::builder().method(method).uri(path);
    let request = request.header("x-user", user);
    let request = match key {
        "" => request,
        key => {
            let key = http::HeaderValue::from_bytes(key.as_bytes()).unwrap();
            request.header("idempotency-key", key)
        }
    };
    request.body(Body::from(body.to_owned())).unwrap()
}

async fn ask(at: &Endpoint, what: &str, user: &str, key: &str, body: &str) -> (u16, bool, String) {
    let mut answer = at.ask(asked(what, user, key, body)).await;
    let read = answer.body_mut().read(3 << 20).await.unwrap();
    let is_again = answer.headers().contains_key("idempotency-replayed");
    let text = String::from_utf8(read.to_vec()).unwrap();
    (answer.status().as_u16(), is_again, text)
}

#[tokio::test(start_paused = true)]
async fn htt_033_a_request_that_comes_twice() {
    let desk = Arc::new(Desk::default());
    let at = routes(IdempotencyMemory::new()).with_state(desk.clone());
    let done = |is_again, text: &str| (202, is_again, text.to_owned());
    assert_eq!(
        ask(&at, "POST /a", "ann", "k", "x").await,
        done(false, "1 x")
    );
    assert_eq!(
        ask(&at, "POST /a", "ann", "k", "x").await,
        done(true, "1 x")
    );
    // Everything else is something else.
    assert_eq!(
        ask(&at, "POST /a", "bob", "k", "x").await,
        done(false, "2 x")
    );
    assert_eq!(
        ask(&at, "POST /b", "ann", "k", "x").await,
        done(false, "3 x")
    );
    assert_eq!(
        ask(&at, "POST /a", "ann", "l", "x").await,
        done(false, "4 x")
    );
    assert_eq!(
        ask(&at, "POST /a", "ann", "", "x").await,
        done(false, "5 x")
    );
    assert_eq!(
        ask(&at, "POST /a", "ann", "", "x").await,
        done(false, "6 x")
    );
    for (what, body) in [("POST /a", "y"), ("POST /a?b", "x")] {
        let (status, _, why) = ask(&at, what, "ann", "k", body).await;
        assert_eq!(status, 422, "{why}");
        assert!(why.contains("another request had this key"));
    }
    let long = "k".repeat(256);
    for key in [&*long, "\u{e9}"] {
        assert_eq!(ask(&at, "POST /a", "ann", key, "x").await.0, 400);
    }
    assert_eq!(ask(&at, "GET /a", "ann", &long, "").await.0, 200);
    assert_eq!(ask(&at, "POST /none", "ann", &long, "").await.0, 404);
    assert_eq!(desk.calls.load(Ordering::SeqCst), 6);

    let again = at.ask(asked("POST /a", "ann", "k", "x")).await;
    assert_eq!(again.headers()["x-own"], "own");
    assert!(!again.headers().contains_key("set-cookie"));

    tokio::time::sleep(9 * MINUTE).await;
    assert_eq!(
        ask(&at, "POST /a", "ann", "k", "x").await,
        done(true, "1 x")
    );
    tokio::time::sleep(MINUTE).await;
    assert_eq!(
        ask(&at, "POST /a", "ann", "k", "y").await,
        done(false, "7 y")
    );
    assert_eq!(
        ask(&at, "PUT /a", "ann", "k", "y").await,
        done(false, "8 y")
    );
    assert_eq!(ask(&at, "POST /a?b", "ann", "m", "x").await.0, 202);
    let moved = ask(&at, "POST /a", "ann", "m", "bx").await;
    assert_eq!(moved.0, 422, "a letter of the query is now in the body");

    let contracts = routes(IdempotencyMemory::new()).contracts();
    let statuses = |contract: &Contract| {
        let answers = contract.answers.iter().filter_map(|it| it.status);
        answers.map(|it| it.as_u16()).collect::<Vec<_>>()
    };
    assert_eq!(
        statuses(&contracts[0]),
        [202, 400, 408, 413, 401, 409, 422, 503]
    );
    assert_eq!(contracts[0].headers[0].name, "idempotency-key");
    assert!(!contracts[0].headers[0].required);
    assert_eq!(statuses(&contracts[2]), [200]);

    let once = Idempotency::of_anybody(IdempotencyMemory::new()).required();
    let strict = Routes::new().post("/", write_nothing).policy(once);
    assert!(strict.contracts()[0].headers[0].required);
    let strict = Endpoint::from(strict);
    let (status, _, why) = ask(&strict, "POST /", "", "", "").await;
    assert_eq!(status, 400);
    assert!(why.contains("needs an `idempotency-key`"));
    assert_eq!(ask(&strict, "POST /", "", "k", "").await.0, 204);
}

async fn write_nothing() -> NoContent {
    NoContent
}

#[tokio::test(start_paused = true)]
async fn htt_034_a_client_that_does_not_wait() {
    let desk = Arc::new(Desk::default());
    desk.open.forget_permits(1000);
    let at = routes(IdempotencyMemory::new()).with_state(desk.clone());
    let calls = || desk.calls.load(Ordering::SeqCst);
    // It is under way, and the client goes away.
    let first = at.ask(asked("POST /a", "ann", "k", "x"));
    assert!(tokio::time::timeout(MINUTE / 60, first).await.is_err());
    assert_eq!(ask(&at, "POST /a", "ann", "k", "x").await.0, 409);
    assert_eq!(ask(&at, "POST /a", "ann", "k", "y").await.0, 422);
    desk.open.add_permits(1);
    tokio::time::sleep(MINUTE / 60).await;
    let again = ask(&at, "POST /a", "ann", "k", "x").await;
    assert_eq!(again, (202, true, "1 x".to_owned()));

    // One that takes too long is given up, and the next one is done.
    let since = tokio::time::Instant::now();
    assert_eq!(ask(&at, "POST /a", "ann", "long", "x").await.0, 503);
    assert_eq!(since.elapsed(), MINUTE);
    desk.open.add_permits(1000);
    assert_eq!(ask(&at, "POST /a", "ann", "long", "x").await.2, "3 x");

    // What was refused or broke was not done.
    for (body, status) in [("refuse", 409), ("break", 500)] {
        for _ in 0..2 {
            let before = calls();
            let (found, is_again, _) = ask(&at, "POST /a", "ann", body, body).await;
            assert_eq!((found, is_again), (status, false));
            assert_eq!(calls(), before + 1);
        }
    }
    for is_again in [false, true] {
        let (status, again, text) = ask(&at, "POST /a", "ann", "full", "full").await;
        assert_eq!((status, again, text.len()), (202, is_again, 1 << 20));
    }
    let before = calls();
    let (status, _, text) = ask(&at, "POST /a", "ann", "large", "large").await;
    assert_eq!((status, text.len()), (202, (1 << 20) + 1));
    let (status, _, why) = ask(&at, "POST /a", "ann", "large", "large").await;
    assert_eq!(status, 409);
    assert!(why.contains("too large to be given again"), "{why}");
    assert_eq!(calls(), before + 1);
}

#[tokio::test]
async fn htt_034_a_server_that_stops() {
    let desk = Arc::new(Desk::default());
    desk.open.forget_permits(1000);
    let store = IdempotencyMemory::new();
    let routes = routes(store.clone());
    let server = Server::bind(([127, 0, 0, 1], 0), routes.with_state(desk.clone())).unwrap();
    let address = server.address();
    let stop = Arc::new(Notify::new());
    let stopped = stop.clone();
    let running = tokio::spawn(server.run(async move { stopped.notified().await }));
    let mut stream = TcpStream::connect(address).await.unwrap();
    let post = b"POST /a HTTP/1.1\r\nhost: here\r\nx-user: ann\r\nidempotency-key: k\r\n\
        content-length: 1\r\n\r\nx";
    stream.write_all(post).await.unwrap();
    while desk.calls.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    drop(stream);
    stop.notify_one();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!running.is_finished());
    desk.open.add_permits(1);
    running.await.unwrap().unwrap();
    let other = self::routes(store).with_state(Arc::default());
    let again = ask(&other, "POST /a", "ann", "k", "x").await;
    assert_eq!(again, (202, true, "1 x".to_owned()));
}

/// Says no, or nothing that makes sense.
#[derive(Clone, Default)]
struct Broken(Arc<Mutex<Vec<&'static str>>>, Arc<AtomicBool>);

impl IdempotencyStore for Broken {
    async fn begin(&self, claim: &Claim, longest: Duration) -> Result<Claimed, CheckError> {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        said.push("begin");
        assert!(longest > MINUTE, "there is time to keep the answer");
        assert_eq!((claim.place.len(), claim.fingerprint.len()), (64, 64));
        if self.1.load(Ordering::SeqCst) {
            return Ok(Claimed::Taken {
                fingerprint: claim.fingerprint.clone(),
                answer: Some(b"nonsense".to_vec()),
            });
        }
        Err("a secret".into())
    }

    async fn finish(&self, _: &Claim, _: Option<(&[u8], Duration)>) -> Result<(), CheckError> {
        unreachable!("nothing was begun")
    }
}

#[tokio::test]
async fn htt_033_a_store_that_does_not_answer() {
    let store = Broken::default();
    let desk = Arc::new(Desk::default());
    let at = routes(store.clone()).with_state(desk.clone());
    let (status, _, why) = ask(&at, "POST /a", "ann", "k", "x").await;
    assert_eq!(status, 503);
    assert!(!why.contains("secret"));
    store.1.store(true, Ordering::SeqCst);
    assert_eq!(ask(&at, "POST /a", "ann", "k", "x").await.0, 500);
    assert_eq!(desk.calls.load(Ordering::SeqCst), 0);
    let none = at.ask(asked("POST /a", "ann", "", "x")).await;
    assert_eq!(none.status(), 202, "it is not asked");
    assert_eq!(store.0.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn htt_034_an_owner_that_comes_too_late() {
    let store = IdempotencyMemory::new();
    let (one, two) = (Claim::new("p", "f", "one"), Claim::new("p", "f", "two"));
    assert_eq!(store.begin(&one, MINUTE).await.unwrap(), Claimed::New);
    tokio::time::sleep(MINUTE).await;
    assert_eq!(store.begin(&two, MINUTE).await.unwrap(), Claimed::New);
    store.finish(&one, Some((b"late", MINUTE))).await.unwrap();
    store.finish(&one, None).await.unwrap();
    let taken = |answer: Option<&[u8]>| Claimed::Taken {
        fingerprint: "f".to_owned(),
        answer: answer.map(<[u8]>::to_vec),
    };
    assert_eq!(store.begin(&one, MINUTE).await.unwrap(), taken(None));
    store.finish(&two, Some((b"it", MINUTE))).await.unwrap();
    assert_eq!(store.begin(&one, MINUTE).await.unwrap(), taken(Some(b"it")));
    tokio::time::sleep(MINUTE).await;
    assert_eq!(store.begin(&one, MINUTE).await.unwrap(), Claimed::New);
}

async fn inside() -> String {
    let span = tracing::Span::current();
    span.metadata().map_or("", |span| span.name()).to_owned()
}

#[tokio::test]
async fn htt_034_what_is_done_belongs_to_the_span_of_the_request() {
    use tracing::Instrument as _;
    let _on = tracing::subscriber::set_default(tracing_subscriber::registry());
    let once = Idempotency::of_anybody(IdempotencyMemory::new());
    let at = Endpoint::from(Routes::new().post("/", inside).policy(once));
    let asked = ask(&at, "POST /", "", "k", "").instrument(tracing::error_span!("outer"));
    assert_eq!(asked.await, (200, false, "outer".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn htt_034_what_is_over_is_thrown_away() {
    let store = IdempotencyMemory::new();
    for round in 0..5 {
        for n in 0..1000 {
            let claim = Claim::new(format!("{round} {n}"), "f", "one");
            assert_eq!(store.begin(&claim, MINUTE).await.unwrap(), Claimed::New);
        }
        tokio::time::sleep(MINUTE).await;
    }
    assert!(store.len() <= 2000, "{}", store.len());
}

#[tokio::test(start_paused = true)]
async fn htt_033_more_answers_than_the_memory_takes() {
    let store = IdempotencyMemory::new();
    let answer = vec![b'x'; 1 << 20];
    let begin = async |n: usize| {
        let claim = Claim::new(n.to_string(), "f", "one");
        (store.begin(&claim, MINUTE).await.is_ok(), claim)
    };
    let mut kept = 0;
    loop {
        let (is_new, claim) = begin(kept).await;
        if !is_new {
            break;
        }
        kept += 1;
        let answer = Some((&*answer, MINUTE));
        store.finish(&claim, answer).await.unwrap();
    }
    assert!((60..70).contains(&kept), "{kept}");
    assert!(begin(0).await.0, "what is there is known still");
    tokio::time::sleep(MINUTE).await;
    let (is_new, claim) = begin(kept).await;
    assert!(is_new);
    assert_eq!(store.len(), 1);
    store.finish(&claim, None).await.unwrap();
    assert_eq!(store.len(), 0);
}
