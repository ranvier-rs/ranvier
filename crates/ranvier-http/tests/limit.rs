//! What 0.61 will bring has to be possible with the public API: a limit of requests
//! for each user, whose answer is in the contract.

use ranvier_http::{
    Body, Contract, FromRequest, Next, Policy, Problem, Reply, Request, Response, Routes, http,
};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct App {
    looks: AtomicUsize,
}

#[derive(Clone)]
struct User(String);

impl FromRequest<App> for User {
    fn describe(contract: &mut Contract) {
        contract.refuses(401, "nobody is signed in");
    }

    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }

    async fn from_request(request: &mut Request, app: &Arc<App>) -> Result<Self, Response> {
        app.looks.fetch_add(1, Ordering::Relaxed);
        let name = request.headers().get("x-user");
        let name = name.and_then(|name| name.to_str().ok());
        let name = name.ok_or_else(|| Problem::new(401, "nobody is signed in").into_response())?;
        Ok(Self(name.to_owned()))
    }
}

/// So many requests for each key, which is taken out of the request.
struct Limit<K> {
    most: u32,
    seen: Mutex<HashMap<String, u32>>,
    key: PhantomData<fn() -> K>,
}

impl<K> Limit<K> {
    fn new(most: u32) -> Self {
        Self {
            most,
            seen: Mutex::default(),
            key: PhantomData,
        }
    }
}

impl<S: Send + Sync + 'static, K: FromRequest<S> + AsRef<str>> Policy<S> for Limit<K> {
    fn describe(&self, contract: &mut Contract) {
        K::describe(contract);
        contract.refuses(429, "too many requests");
    }

    async fn around(&self, mut request: Request, state: &Arc<S>, next: Next) -> Response {
        let key = match K::take(&mut request, state).await {
            Ok(key) => key,
            Err(response) => return response,
        };
        let count = {
            let mut seen = self.seen.lock().expect("nobody panics while it is held");
            let count = seen.entry(key.as_ref().to_owned()).or_default();
            *count += 1;
            *count
        };
        if count > self.most {
            let mut answer = Problem::new(429, "too many requests").into_response();
            let wait = http::HeaderValue::from_static("60");
            answer.headers_mut().insert("retry-after", wait);
            return answer;
        }
        next.run(request).await
    }
}

impl AsRef<str> for User {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[tokio::test]
async fn a_limit_for_each_user_is_a_policy() {
    async fn hello(User(name): User) -> String {
        format!("hello {name}")
    }
    let routes = Routes::new()
        .get("/", hello)
        .policy(Limit::<User>::new(2))
        .require::<User>();
    let answers = &routes.contracts()[0].answers;
    let answers = answers.iter().filter_map(|it| it.status);
    let answers: Vec<u16> = answers.map(|it| it.as_u16()).collect();
    assert_eq!(answers, [401, 200, 429]);

    let app = Arc::new(App::default());
    let endpoint = routes.with_state(app.clone());
    let ask = async |name| {
        let request = http::Request::get("/").header("x-user", name);
        endpoint.ask(request.body(Body::empty()).unwrap()).await
    };
    for (name, status) in [("ann", 200), ("ann", 200), ("ann", 429), ("bob", 200)] {
        assert_eq!(ask(name).await.status(), status, "{name}");
    }
    assert_eq!(ask("ann").await.headers()["retry-after"], "60");
    let looks = app.looks.load(Ordering::Relaxed);
    assert_eq!(looks, 5, "once for each request, whoever asks for it");
}
