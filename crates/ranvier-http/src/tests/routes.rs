//! The way of a request.

use super::*;
use std::marker::PhantomData;
use std::sync::Mutex;

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

impl Log {
    fn say(&self, text: impl Into<String>) {
        self.0.lock().unwrap().push(text.into());
    }
    fn take(&self) -> String {
        std::mem::take(&mut *self.0.lock().unwrap()).join(" ")
    }
}

/// Says when it begins and when it ends.
struct Says(&'static str);
impl Policy<Log> for Says {
    fn describe(&self, contract: &mut Contract) {
        contract.refuses(400 + self.0.len() as u16, self.0);
    }
    async fn around(&self, request: Request, log: &Arc<Log>, next: Next) -> Response {
        let path = next.contract().map_or("-", |contract| &contract.path);
        log.say(format!("{}({path}", self.0));
        let response = next.run(request).await;
        log.say(format!("{}){}", self.0, response.status().as_u16()));
        response
    }
}

/// A layer that says the same.
#[derive(Clone)]
struct SaysOutside(&'static str, Arc<Log>);
#[derive(Clone)]
struct SaysWith<T>(SaysOutside, T);
impl<T> tower_layer::Layer<T> for SaysOutside {
    type Service = SaysWith<T>;
    fn layer(&self, inner: T) -> SaysWith<T> {
        self.1.say(format!("made:{}", self.0));
        SaysWith(self.clone(), inner)
    }
}
impl<T: tower_service::Service<Request>> tower_service::Service<Request> for SaysWith<T> {
    type Response = T::Response;
    type Error = T::Error;
    type Future = T::Future;
    fn poll_ready(
        &mut self,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), T::Error>> {
        self.1.poll_ready(cx)
    }
    fn call(&mut self, request: Request) -> T::Future {
        self.0.1.say(self.0.0);
        self.1.call(request)
    }
}

struct Arg<const N: usize>;
impl<const N: usize> FromRequest<Log> for Arg<N> {
    fn describe(_: &mut Contract) {}
    async fn from_request(_: &mut Request, log: &Arc<Log>) -> Result<Self, Response> {
        log.say(format!("arg{N}"));
        Ok(Self)
    }
}

async fn both(_: Arg<1>, _: Arg<2>, State(log): State<Log>) -> &'static str {
    log.say("handler");
    "done"
}

#[tokio::test]
async fn htt_010_the_way_of_a_request() {
    let log = Arc::new(Log::default());
    let layer = |name| SaysOutside(name, log.clone());
    let inner = Routes::new()
        .policy(Says("p3"))
        .get("/", both)
        .layer(layer("l3"))
        .get("/x/{id}", both)
        .policy(Says("p4"))
        .layer(layer("l4"));
    let routes = Routes::new()
        .layer(layer("l1"))
        .policy(Says("p1"))
        .nest("/in", inner)
        .get("/out", both)
        .layer(layer("l2"))
        .policy(Says("p2"));
    let made = "made:l3 made:l4 made:l1 made:l2";
    assert_eq!(log.take(), made, "each of them once, for all routes");
    let endpoint = routes.with_state(log.clone());

    assert_eq!(text(&endpoint, "GET", "/out").await, "done");
    let out = "l1 l2 p1(/out p2(/out arg1 arg2 handler p2)200 p1)200";
    assert_eq!(log.take(), out);
    assert_eq!(text(&endpoint, "GET", "/in/x/7").await, "done");
    let path = "/in/x/{id}";
    let inside = format!(
        "l1 l2 p1({path} p2({path} l3 l4 p3({path} p4({path} arg1 arg2 handler \
         p4)200 p3)200 p2)200 p1)200"
    );
    assert_eq!(log.take(), inside);
    answer(&endpoint, "GET", "/in").await;
    assert!(log.take().contains("p4(/in arg1"));

    let deep = Routes::new().get("/c", both).policy(Says("c"));
    let deep = Routes::new().nest("/b", deep).policy(Says("b"));
    let deep = Routes::new().nest("/a", deep).policy(Says("a"));
    answer(&deep.with_state(log.clone()), "GET", "/a/b/c").await;
    let begins = "a(/a/b/c b(/a/b/c c(/a/b/c arg1";
    assert!(log.take().starts_with(begins));
}

#[tokio::test]
async fn htt_018_what_has_no_route() {
    let log = Arc::new(Log::default());
    let nested = Routes::new().get("/a", both).policy(Says("in"));
    let routes = Routes::new()
        .nest("/n", nested)
        .post("/b", both)
        .policy(Says("p"))
        .layer(SaysOutside("l", log.clone()));
    log.take();
    let endpoint = routes.with_state(log.clone());
    for (path, status) in [("/n/b", 404), ("/b", 405)] {
        assert_eq!(answer(&endpoint, "GET", path).await.status(), status);
        assert_eq!(log.take(), format!("l p(- p){status}"), "{path}");
    }
    let refusal = answer(&endpoint, "GET", "/b").await;
    assert_eq!(refusal.headers()["allow"], "POST");
}

/// Who asks, as the first look says.
#[derive(Clone, Debug, PartialEq)]
struct Member(usize);
impl FromRequest<App> for Member {
    fn describe(contract: &mut Contract) {
        contract.refuses(401, "who are you?");
    }
    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }
    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        let look = app.calls.fetch_add(1, Ordering::SeqCst);
        match request.headers().contains_key("x-user") {
            true => Ok(Self(look as usize)),
            false => Err(Problem::new(401, "who are you?").into_response()),
        }
    }
}
struct Sees<G>(PhantomData<fn() -> G>);
impl<G: FromRequest<App>> Policy<App> for Sees<G> {
    fn describe(&self, contract: &mut Contract) {
        G::describe(contract);
    }
    async fn around(&self, mut request: Request, app: &Arc<App>, next: Next) -> Response {
        match G::take(&mut request, app).await {
            Ok(_) => next.run(request).await,
            Err(response) => response,
        }
    }
}

#[tokio::test]
async fn htt_011_who_asks_is_looked_up_once() {
    async fn who(Member(one): Member, _: State<App>, Member(two): Member) -> String {
        format!("{one} {two}")
    }
    let app = Arc::new(App::default());
    let routes = Routes::new()
        .get("/", who)
        .require::<Member>()
        .policy(Sees::<Member>(PhantomData));
    let endpoint = routes.with_state(app.clone());
    for look in 0..2 {
        let request = http::Request::get("/").header("x-user", "ann");
        let mut answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        let text = answer.body_mut().read(100).await.unwrap();
        assert_eq!(text, format!("{look} {look}"));
    }
    assert_eq!(answer(&endpoint, "GET", "/").await.status(), 401);
    assert_eq!(answer(&endpoint, "GET", "/none").await.status(), 401);
    assert_eq!(app.calls.load(Ordering::SeqCst), 4);
}

#[test]
fn htt_011_there_is_one_body() {
    async fn two(_: Json<u32>, _: bytes::Bytes) {}
    async fn one(_: Json<Point>) -> NoContent {
        NoContent
    }
    #[allow(clippy::unused_async)]
    async fn twice(body: Json<u32>, bytes: bytes::Bytes) -> NoContent {
        two(body, bytes).await;
        NoContent
    }
    let routes = Routes::<App>::new;
    let why = panics(|| routes().put("/a", twice));
    assert_eq!(why, "PUT /a takes the body of the request twice");
    let outside = Routes::new()
        .nest("/in", routes().post("/b", one))
        .policy(Sees::<Json<u32>>(PhantomData));
    let why = "POST /in/b takes the body of the request twice";
    assert_eq!(panics(|| outside.contracts()), why);
    assert_eq!(panics(|| outside.with_state(Arc::default())), why);
    let alone = routes().post("/b", hello).require::<Json<u32>>();
    assert!(alone.contracts()[0].body.is_some());
}

#[tokio::test]
async fn htt_012_groups_in_groups() {
    async fn id(Path(id): Path<String>) -> String {
        id
    }
    async fn two(Path((one, two)): Path<(u32, String)>) -> String {
        format!("{two} of {one}")
    }
    let inner = || Routes::<()>::new().get("/", hello).get("/{name}", two);
    let endpoint = Endpoint::from(
        Routes::new()
            .nest("/users/{user}/things", inner())
            .nest("/", Routes::new().get("/", hello).get("/{id}", id))
            .post("/{id}", hello),
    );
    for (path, expected) in [
        ("/", "\"hello\""),
        ("/x%20y%2Fz", "x y/z"),
        ("/users/7/things", "\"hello\""),
        ("/users/7/things/pen", "pen of 7"),
    ] {
        assert_eq!(text(&endpoint, "GET", path).await, expected, "{path}");
    }
    assert_eq!(
        answer(&endpoint, "GET", "/users/7/things/").await.status(),
        404
    );
    let refusal = answer(&endpoint, "PUT", "/x").await;
    assert_eq!(refusal.headers()["allow"], "GET, HEAD, POST");

    let taken = || Routes::<()>::new().get("/a/{id}", hello);
    let why = panics(|| taken().nest("/a", Routes::new().get("/{id}", hello)));
    assert_eq!(why, "GET /a/{id} has two handlers");
    let why = panics(|| taken().nest("/a", Routes::new().get("/{name}", hello)));
    assert!(why.contains("cannot be used"), "{why}");
    let why = panics(|| taken().nest("a", inner()));
    assert_eq!(why, r#"the prefix "a" has no / at its beginning"#);
    let why = panics(|| taken().nest("/{name}", inner()));
    assert!(why.contains(r#"two parameters "name""#), "{why}");
}

#[tokio::test]
async fn htt_002_any_method_and_every_one() {
    async fn name(method: http::Method) -> String {
        method.to_string()
    }
    async fn rest() -> &'static str {
        "rest"
    }
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/a", name)
            .post("/a", name)
            .put("/a", name)
            .patch("/a", name)
            .delete("/a", name)
            .on(http::Method::OPTIONS, "/a", name)
            .any("/b", name)
            .get("/b", async || "own")
            .any("/{*rest}", rest),
    );
    for method in ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
        assert_eq!(text(&endpoint, method, "/a").await, method);
        let own = matches!(method, "GET" | "HEAD");
        let expected = if own { "own" } else { method };
        assert_eq!(text(&endpoint, method, "/b").await, expected);
        assert_eq!(text(&endpoint, method, "/c/d").await, "rest");
    }
    assert_eq!(answer(&endpoint, "TRACE", "/a").await.status(), 405);
    assert_eq!(text(&endpoint, "PURGE", "/b").await, "PURGE");
    assert_eq!(answer(&endpoint, "GET", "/").await.status(), 404);
}

#[tokio::test]
async fn htt_007_a_policy_that_panics() {
    struct Panics;
    impl Policy<()> for Panics {
        fn describe(&self, _: &mut Contract) {}
        async fn around(&self, _: Request, _: &Arc<()>, _: Next) -> Response {
            panic!("a secret")
        }
    }
    let endpoint = Endpoint::from(Routes::new().get("/", hello).policy(Panics));
    let mut answer = answer(&endpoint, "GET", "/").await;
    assert_eq!(answer.status(), 500);
    let body = answer.body_mut().read(1000).await.unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("secret"));
}

/// The first time.
struct Breaks(AtomicU32);
impl<S: Send + Sync + 'static> Policy<S> for Breaks {
    fn describe(&self, _: &mut Contract) {}
    async fn around(&self, request: Request, _: &Arc<S>, next: Next) -> Response {
        assert!(self.0.fetch_add(1, Ordering::SeqCst) > 0, "a bug");
        next.run(request).await
    }
}

#[tokio::test]
async fn htt_007_what_is_around_a_policy_that_panics() {
    let once = Idempotency::of_anybody(IdempotencyMemory::new());
    let group = Routes::<()>::new()
        .post("/", hello)
        .policy(Breaks(AtomicU32::new(0)));
    let breaks = tower::util::MapRequestLayer::new(|_: Request| -> Request { panic!("no") });
    let routes = Routes::new()
        .nest("/in", group)
        .nest("/layer", Routes::new().post("/", hello).layer(breaks))
        .policy(once)
        .policy(SafeHeaders::new());
    let endpoint = Endpoint::from(routes);
    for (path, status) in [("/in", 500), ("/in", 200), ("/layer", 500)] {
        let request = http::Request::post(path).header("idempotency-key", path);
        let answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        assert_eq!(answer.status(), status);
        assert!(answer.headers().contains_key("x-frame-options"));
    }
}

#[tokio::test]
async fn htt_018_what_there_is_behind_a_guard() {
    let own = Routes::new()
        .get("/thing", hello)
        .on(http::Method::HEAD, "/thing", hello)
        .get("/both", hello)
        .require::<Member>();
    let routes = Routes::new().nest("/", own).post("/both", hello);
    let endpoint = routes.with_state(Arc::default());
    let ask = async |path, user: Option<&str>| {
        let mut request = http::Request::delete(path);
        if let Some(user) = user {
            request = request.header("x-user", user);
        }
        let answer = endpoint.ask(request.body(Body::empty()).unwrap()).await;
        let allow = answer.headers().get("allow");
        let allow = allow.map(|allow| allow.to_str().unwrap().to_owned());
        (answer.status().as_u16(), allow.unwrap_or_default())
    };
    assert_eq!(ask("/thing", None).await, (401, String::new()));
    let methods = "GET, HEAD".to_owned();
    assert_eq!(ask("/thing", Some("ann")).await, (405, methods));
    // Everybody may know this one.
    assert_eq!(ask("/both", None).await.0, 405);
}

#[tokio::test]
async fn htt_004_a_letter_that_is_escaped() {
    async fn show(Path(name): Path<String>) -> String {
        name
    }
    let private = Routes::new().get("/new", hello).get("/{id}", show);
    let endpoint = Endpoint::from(Routes::<()>::new().nest("/private", private));
    for (path, expected) in [
        ("/%70rivate/new", "\"hello\""),
        ("/private/%6E%65w", "\"hello\""),
        ("/private/a%2Fb", "a/b"),
        ("/private/%2570", "%70"),
        ("/private/100%25", "100%"),
        ("/private/%ED%95%9C%20a", "\u{d55c} a"),
    ] {
        let answer = text(&endpoint, "GET", path).await;
        assert_eq!(answer, expected, "{path}");
    }
    for path in ["/private/%", "/private/%4", "/private/%zz"] {
        assert_eq!(text(&endpoint, "GET", path).await, path[9..], "{path}");
    }
    assert_eq!(
        answer(&endpoint, "GET", "/private%2Fnew").await.status(),
        404
    );
}
