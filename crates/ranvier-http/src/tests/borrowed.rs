//! Layers and services of others.

use super::*;
use std::convert::Infallible;
use tower_http::compression::CompressionLayer;
use tower_http::decompression::RequestDecompressionLayer;
use tower_http::limit::RequestBodyLimitLayer;

async fn long() -> String {
    "long ".repeat(1000)
}

async fn count(bytes: bytes::Bytes) -> String {
    bytes.len().to_string()
}

async fn post(endpoint: &Endpoint, path: &str, encoding: &str, body: Body) -> (u16, String) {
    let request = http::Request::post(path).header("content-encoding", encoding);
    let mut answer = endpoint.ask(request.body(body).unwrap()).await;
    let body = answer.body_mut().read(10_000).await.unwrap();
    (
        answer.status().as_u16(),
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn htt_014_layers_that_change_the_body() {
    let endpoint = Endpoint::from(
        Routes::new()
            .get("/long", long)
            .post("/count", count)
            .layer(CompressionLayer::new())
            .layer(RequestDecompressionLayer::new()),
    );
    let request = || http::Request::get("/long").header("accept-encoding", "gzip");
    let mut small = endpoint.ask(request().body(Body::empty()).unwrap()).await;
    assert_eq!(small.headers()["content-encoding"], "gzip");
    let small = small.body_mut().read(1000).await.unwrap();
    let answer = post(&endpoint, "/count", "gzip", small.into()).await;
    assert_eq!(answer, (200, "5000".into()));
    let (status, _) = post(&endpoint, "/count", "gzip", "not that".into()).await;
    assert_eq!(status, 400, "the body did not arrive");
}

#[tokio::test]
async fn htt_014_a_layer_that_answers_itself() {
    let limited = Routes::new()
        .post("/", count)
        .layer(RequestBodyLimitLayer::new(3));
    let endpoint = Endpoint::from(Routes::new().nest("/small", limited).post("/large", count));
    let post = async |path| post(&endpoint, path, "identity", "four".into()).await.0;
    assert_eq!(post("/small").await, 413);
    assert_eq!(post("/large").await, 200);
}

#[tokio::test]
async fn htt_014_a_layer_that_fails() {
    #[derive(Clone)]
    struct Fails;
    impl tower_service::Service<Request> for Fails {
        type Response = Response;
        type Error = &'static str;
        type Future = std::future::Ready<Result<Response, &'static str>>;
        fn poll_ready(
            &mut self,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), &'static str>> {
            std::task::Poll::Ready(Err("a secret"))
        }
        fn call(&mut self, _: Request) -> Self::Future {
            std::future::ready(Ok(Response::new("it was not ready".into())))
        }
    }
    let fails = tower::layer::layer_fn(|_: Inner| Fails);
    let forgets = tower::layer::layer_fn(|inner: Inner| {
        tower::ServiceExt::map_request(inner, |_: Request| Request::new(Body::empty()))
    });
    let all = [
        Routes::new().get("/", hello).layer(fails),
        Routes::new().get("/", hello).layer(forgets),
        Routes::new().service("/", Fails),
    ];
    for routes in all {
        let text = text(&Endpoint::from(routes), "GET", "/").await;
        assert!(text.contains("\"status\":500"), "{text}");
        assert!(!text.contains("secret"), "{text}");
    }
}

/// One that is made for each route would let as many in as there are routes.
#[tokio::test(start_paused = true)]
async fn htt_010_a_layer_that_counts() {
    async fn slow() -> &'static str {
        tokio::time::sleep(MINUTE).await;
        "done"
    }
    let layer = tower::limit::ConcurrencyLimitLayer::new(1);
    let group = Routes::new().get("/a", slow).get("/b", slow).layer(layer);
    let endpoint = Endpoint::from(Routes::new().nest("/g", group));
    let since = tokio::time::Instant::now();
    let both = tokio::join!(
        text(&endpoint, "GET", "/g/a"),
        text(&endpoint, "GET", "/g/b")
    );
    assert_eq!(both, ("done".into(), "done".into()));
    assert_eq!(since.elapsed(), 2 * MINUTE);
}

#[tokio::test]
async fn htt_013_a_service_of_somebody_else() {
    async fn echo(request: Request) -> Result<http::Response<String>, Infallible> {
        Ok(http::Response::new(format!(
            "{} {}",
            request.method(),
            request.uri()
        )))
    }
    let echo = tower::service_fn(echo);
    let refuse = Routes::<App>::new().service("/", echo).require::<User>();
    let routes = Routes::new()
        .get("/files/own", hello)
        .service("/files", echo)
        .service("/of/{user}/files/", echo)
        .nest("/closed", refuse)
        .nest("/api/v1", Routes::new().service("/raw", echo))
        .nest("/", Routes::new().service("/as", echo));
    let contracts = routes.contracts();
    assert!(
        contracts[1..]
            .iter()
            .all(|it| it.internal && it.method.is_none())
    );
    let endpoint = routes.with_state(Arc::default());
    for (path, expected) in [
        ("/files", "PUT /"),
        ("/files/", "PUT /"),
        ("/files?x=1", "PUT /?x=1"),
        ("/files/a/b%20c?x=1&y", "PUT /a/b%20c?x=1&y"),
        ("/files//a", "PUT //a"),
        ("/of/ann/files/a", "PUT /a"),
        ("/api/v1/raw/a?x", "PUT /a?x"),
        ("/api/v1/raw", "PUT /"),
        ("/as/a", "PUT /a"),
    ] {
        assert_eq!(text(&endpoint, "PUT", path).await, expected, "{path}");
    }
    assert_eq!(text(&endpoint, "GET", "/files/own").await, "\"hello\"");
    for (path, below) in [("/closed", "/"), ("/closed/", "/"), ("/closed/x/y", "/x/y")] {
        assert_eq!(answer(&endpoint, "GET", path).await.status(), 401, "{path}");
        let known = http::Request::get(path).header("x-user", "ann");
        let mut known = endpoint.ask(known.body(Body::empty()).unwrap()).await;
        let seen = known.body_mut().read(100).await.unwrap();
        assert_eq!(seen, format!("GET {below}"), "{path}");
    }

    // One for everything that is left gets it as it is.
    let all = Endpoint::from(Routes::new().get("/a", hello).service("/", echo));
    assert_eq!(text(&all, "GET", "/a").await, "\"hello\"");
    for path in ["/", "/b", "/b/c?d"] {
        assert_eq!(text(&all, "GET", path).await, format!("GET {path}"));
    }
    let why = panics(|| {
        Routes::<()>::new()
            .service("/a", echo)
            .get("/a/{id}", hello)
    });
    assert!(why.contains("cannot be used"), "{why}");
}

/// The clients of an application may know another form of errors. A layer writes all of them in
/// it, also those of the library.
#[tokio::test]
async fn htt_005_errors_in_the_form_of_the_application() {
    use tower::util::MapResponseLayer;

    let own = |mut response: Response| {
        if let Some(problem) = response.extensions_mut().remove::<Problem>() {
            *response.body_mut() = Body::from(format!("({})", problem.detail()));
        }
        response
    };
    let routes = Routes::new().post("/count", count).get("/a", hello);
    let endpoint = Endpoint::from(routes.layer(MapResponseLayer::new(own)));
    for (method, path, status, expected) in [
        ("GET", "/a", 200, "\"hello\""),
        ("GET", "/b", 404, "(there is nothing here)"),
        ("DELETE", "/a", 405, "(this cannot be done here)"),
    ] {
        let mut answer = answer(&endpoint, method, path).await;
        assert_eq!(answer.status(), status);
        let body = answer.body_mut().read(1000).await.unwrap();
        assert_eq!(body, expected);
    }
}

/// The endpoint is a service itself, so that one application can be in another.
#[tokio::test]
async fn htt_013_an_endpoint_in_an_endpoint() {
    let inner = Routes::new().post("/double", double);
    let outer = Routes::new().service("/v1", inner.with_state(Arc::default()));
    let running = Endpoint::from(outer);
    let request = http::Request::post("/v1/double")
        .header("x-user", "ann")
        .header("content-type", "application/json");
    let request = request.body(Body::from(r#"{"x":2}"#)).unwrap();
    let mut answer = running.ask(request).await;
    assert_eq!(answer.body_mut().read(100).await.unwrap(), r#"{"x":4}"#);
    // Also with the body of somebody else.
    let request = http::Request::get("/v1/none").body(String::new()).unwrap();
    let answer = tower::ServiceExt::oneshot(running, request).await.unwrap();
    assert_eq!(answer.status(), 404);
}

#[tokio::test]
async fn htt_013_files() {
    let files = tower_http::services::ServeDir::new(env!("CARGO_MANIFEST_DIR"));
    let endpoint = Endpoint::from(Routes::new().service("/files", files));
    let manifest = text(&endpoint, "GET", "/files/Cargo.toml").await;
    assert!(manifest.contains("ranvier-http"), "{manifest}");
    assert_eq!(answer(&endpoint, "GET", "/files/none").await.status(), 404);
    let up = answer(&endpoint, "GET", "/files/../../Cargo.toml").await;
    assert_eq!(up.status(), 404);
}
