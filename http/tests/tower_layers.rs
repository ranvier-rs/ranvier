//! The tower boundary: real `tower-http` layers and services around an ingress.

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use ranvier_core::iam::IamIdentity;
use ranvier_core::{Bus, Outcome, Transition};
use ranvier_http::guards;
use ranvier_http::prelude::*;
use ranvier_http::{Body, BoxError};
use ranvier_runtime::Axon;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tower::ServiceBuilder;
use tower_http::compression::CompressionLayer;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

/// Serve `ingress` on a real listener and return its address.
async fn serve(ingress: HttpIngress<()>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = ingress.into_raw_service(());
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let service = service.clone();
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    address
}

async fn send(address: std::net::SocketAddr, request: http::request::Builder) -> Response<Bytes> {
    send_body(address, request, Full::<Bytes>::default()).await
}

async fn send_body<B>(
    address: std::net::SocketAddr,
    request: http::request::Builder,
    body: B,
) -> Response<Bytes>
where
    B: http_body::Body + Send + 'static,
    B::Data: Send,
    B::Error: Into<BoxError>,
{
    let stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let request = request
        .header("host", "test.local")
        .body(Box::pin(body))
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    let (parts, body) = response.into_parts();
    Response::from_parts(parts, body.collect().await.unwrap().to_bytes())
}

fn get(path: &str) -> http::request::Builder {
    Request::builder().uri(path)
}

#[derive(Clone)]
struct Say(&'static str);

#[async_trait::async_trait]
impl Transition<(), String> for Say {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        Outcome::next(self.0.to_string())
    }
}

fn say(text: &'static str) -> Axon<(), String, String, ()> {
    Axon::simple::<String>("say").then(Say(text))
}

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
struct Note {
    text: String,
}

#[derive(Clone)]
struct NoteLength(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<Note, usize> for NoteLength {
    type Error = String;
    type Resources = ();
    async fn run(&self, note: Note, _: &(), _: &mut Bus) -> Outcome<usize, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Outcome::next(note.text.len())
    }
}

fn note_length(calls: &Arc<AtomicUsize>) -> Axon<Note, usize, String, ()> {
    Axon::typed::<Note, String>("note-length").then(NoteLength(calls.clone()))
}

#[tokio::test]
async fn cors_layer_answers_preflight_and_marks_every_response() {
    let address = serve(
        Ranvier::http::<()>()
            .get("/api", say("ok"))
            .health_endpoint("/health")
            .layer(CorsLayer::permissive()),
    )
    .await;

    let preflight = send(
        address,
        get("/not-a-route")
            .method(Method::OPTIONS)
            .header("origin", "https://ui.example")
            .header("access-control-request-method", "POST"),
    )
    .await;
    assert_eq!(preflight.status(), StatusCode::OK);
    assert_eq!(preflight.headers()["access-control-allow-origin"], "*");
    assert_eq!(preflight.headers()["access-control-allow-methods"], "*");

    for (path, status) in [("/api", 200), ("/health", 200), ("/missing", 404)] {
        let response = send(address, get(path).header("origin", "https://ui.example")).await;
        assert_eq!(response.status(), status, "{path}");
        assert_eq!(response.headers()["access-control-allow-origin"], "*");
    }
}

#[tokio::test]
async fn service_builder_stack_and_trace_layer_fit_together() {
    let address = serve(
        Ranvier::http::<()>()
            .get("/text", say(include_str!("tower_layers.rs")))
            .timeout_layer(Duration::from_secs(30))
            .layer(
                ServiceBuilder::new()
                    .layer(PropagateRequestIdLayer::x_request_id())
                    .layer(CorsLayer::permissive())
                    .layer(TimeoutLayer::with_status_code(
                        StatusCode::GATEWAY_TIMEOUT,
                        Duration::from_secs(60),
                    ))
                    .layer(RequestBodyLimitLayer::new(1024 * 1024))
                    .layer(CompressionLayer::new()),
            )
            .layer(TraceLayer::new_for_http())
            .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid)),
    )
    .await;

    let plain = send(address, get("/text")).await;
    assert_eq!(plain.status(), StatusCode::OK);
    assert_eq!(plain.body().as_ref(), include_bytes!("tower_layers.rs"));
    let id = plain.headers()["x-request-id"].to_str().unwrap();
    assert!(uuid::Uuid::parse_str(id).is_ok(), "{id}");

    let zipped = send(address, get("/text").header("accept-encoding", "gzip")).await;
    assert_eq!(zipped.headers()[header::CONTENT_ENCODING], "gzip");
    assert!(zipped.body().len() < plain.body().len() / 2);
}

#[tokio::test]
async fn the_layer_added_last_is_the_outermost() {
    let set = |value: &'static str| {
        SetResponseHeaderLayer::overriding(
            http::HeaderName::from_static("x-order"),
            http::HeaderValue::from_static(value),
        )
    };
    let address = serve(
        Ranvier::http::<()>()
            .get("/", say("ok"))
            .layer(set("inner"))
            .layer(set("outer")),
    )
    .await;
    // The outer layer writes last on the way out.
    assert_eq!(send(address, get("/")).await.headers()["x-order"], "outer");
}

#[tokio::test]
async fn body_limit_answers_413_with_and_without_a_declared_length() {
    let calls = Arc::new(AtomicUsize::new(0));
    let address = serve(
        Ranvier::http::<()>()
            .post_typed_json_out("/notes", note_length(&calls))
            .layer(RequestBodyLimitLayer::new(64)),
    )
    .await;
    let post = || get("/notes").method(Method::POST);
    let note = |length: usize| format!(r#"{{"text":"{}"}}"#, "x".repeat(length));

    let accepted = send_body(address, post(), Full::new(Bytes::from(note(5)))).await;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(accepted.body().as_ref(), b"5");

    let declared = send_body(address, post(), Full::new(Bytes::from(note(500)))).await;
    assert_eq!(declared.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // A streamed body has no Content-Length: the limit is met while reading.
    let frames = futures_util::stream::iter(
        note(500)
            .into_bytes()
            .chunks(40)
            .map(|chunk| {
                Ok::<_, std::io::Error>(http_body::Frame::data(Bytes::copy_from_slice(chunk)))
            })
            .collect::<Vec<_>>(),
    );
    let chunked = send_body(address, post(), http_body_util::StreamBody::new(frames)).await;
    assert_eq!(chunked.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_failing_layer_becomes_a_500_response() {
    let address = serve(
        Ranvier::http::<()>()
            .get("/", say("ok"))
            .layer(tower::layer::layer_fn(|_inner| {
                tower::service_fn(|_request: Request<Body>| async {
                    Err::<Response<Body>, _>(std::io::Error::other("private detail"))
                })
            })),
    )
    .await;
    let response = send(address, get("/")).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!String::from_utf8_lossy(response.body()).contains("private detail"));
}

#[tokio::test]
async fn fallback_service_serves_files_and_leaves_routes_alone() {
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<p>shell</p>").unwrap();
    std::fs::write(dist.path().join("app.js"), "run()").unwrap();
    let files = ServeDir::new(dist.path()).fallback(ServeFile::new(dist.path().join("index.html")));
    let address = serve(
        Ranvier::http::<()>()
            .get("/api/ping", say("pong"))
            .fallback_service(files),
    )
    .await;

    assert_eq!(
        send(address, get("/api/ping")).await.body().as_ref(),
        b"pong"
    );
    let script = send(address, get("/app.js")).await;
    assert_eq!(script.body().as_ref(), b"run()");
    assert_eq!(script.headers()[header::CONTENT_TYPE], "text/javascript");
    let deep_link = send(address, get("/orders/42")).await;
    assert_eq!(deep_link.status(), StatusCode::OK);
    assert_eq!(deep_link.body().as_ref(), b"<p>shell</p>");
    let head = send(address, get("/app.js").method(Method::HEAD)).await;
    assert_eq!(head.status(), StatusCode::OK);
    assert!(head.body().is_empty());
    let escape = send(address, get("/..%2f..%2fetc/passwd")).await;
    assert_eq!(escape.body().as_ref(), b"<p>shell</p>");
}

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
struct Quantity {
    count: u32,
}

#[derive(Clone)]
struct Reserve;

#[async_trait::async_trait]
impl Transition<Quantity, String> for Reserve {
    type Error = String;
    type Resources = ();
    async fn run(&self, wanted: Quantity, _: &(), _: &mut Bus) -> Outcome<String, String> {
        match wanted.count {
            0 => Outcome::effect_unknown(),
            1..=9 => Outcome::next(format!("reserved {}", wanted.count)),
            _ => Outcome::fault("only 9 left".to_string()),
        }
    }
}

/// `{"success":false,"message":...}`, the format of an imaginary application.
fn app_error(status: StatusCode, message: &str) -> HttpResponse {
    (
        status,
        ranvier_http::Json(serde_json::json!({"success": false, "message": message})),
    )
        .into_response()
}

#[tokio::test]
async fn an_application_answers_every_error_in_its_own_format() {
    let own_format = tower::util::MapResponseLayer::new(|response: Response<Body>| match response
        .extensions()
        .get::<ErrorMessage>()
    {
        Some(ErrorMessage(message)) => app_error(response.status(), message).map(Body::new),
        None => response,
    });
    let address = serve(
        Ranvier::http::<()>()
            .route_method_typed_with_error(
                Method::POST,
                "/reserve",
                Axon::typed::<Quantity, String>("reserve").then(Reserve),
                |fault: &String| app_error(StatusCode::CONFLICT, fault),
            )
            .layer(own_format),
    )
    .await;
    let post = |body: &'static str| {
        send_body(
            address,
            Request::post("/reserve"),
            Full::new(Bytes::from_static(body.as_bytes())),
        )
    };

    assert_eq!(post(r#"{"count":3}"#).await.body().as_ref(), b"reserved 3");
    let fault = post(r#"{"count":12}"#).await;
    assert_eq!(fault.status(), StatusCode::CONFLICT);
    assert_eq!(
        fault.body().as_ref(),
        br#"{"message":"only 9 left","success":false}"#
    );
    let broken = post("{").await;
    assert_eq!(broken.status(), StatusCode::BAD_REQUEST);
    let broken: serde_json::Value = serde_json::from_slice(broken.body()).unwrap();
    assert_eq!(broken["success"], false);
    assert!(
        broken["message"]
            .as_str()
            .unwrap()
            .starts_with("Invalid request body")
    );
    // An unknown effect is not a success, and not the application's error.
    let unknown = post(r#"{"count":0}"#).await;
    assert_eq!(unknown.status(), StatusCode::CONFLICT);
    let unknown: serde_json::Value = serde_json::from_slice(unknown.body()).unwrap();
    assert_eq!(unknown["reconciliation_required"], true);
}

#[derive(Clone, Debug, PartialEq)]
struct Tenant(String);

#[derive(Clone)]
struct TenantOfRequest;

#[async_trait::async_trait]
impl Transition<(), (String, String, String)> for TenantOfRequest {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), bus: &mut Bus) -> Outcome<(String, String, String), String> {
        Outcome::next((
            bus.read::<Tenant>()
                .map(|t| t.0.clone())
                .unwrap_or_default(),
            bus.read::<RequestId>()
                .map(|id| id.0.clone())
                .unwrap_or_default(),
            bus.path_param::<String>("name").unwrap_or_default(),
        ))
    }
}

#[tokio::test]
async fn layer_values_request_id_and_path_reach_the_bus() {
    let tenant = tower::util::MapRequestLayer::new(|mut request: Request<Body>| {
        request.extensions_mut().insert(Tenant("acme".into()));
        request
    });
    // The bridge is registered after the route and still applies to it.
    let address = serve(
        Ranvier::http::<()>()
            .get_json_out(
                "/hello/:name",
                Axon::simple::<String>("tenant").then(TenantOfRequest),
            )
            .bus_from_extension::<Tenant>()
            .layer(tenant),
    )
    .await;
    let response = send(address, get("/hello/kim").header("x-request-id", "req-7")).await;
    assert_eq!(response.body().as_ref(), br#"["acme","req-7","kim"]"#);
}

#[derive(Clone)]
struct Caller;

#[async_trait::async_trait]
impl Transition<(), String> for Caller {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), bus: &mut Bus) -> Outcome<String, String> {
        Outcome::next(match bus.read::<PeerAddr>() {
            Some(PeerAddr(address)) => address.to_string(),
            None => "unknown".to_string(),
        })
    }
}

#[tokio::test]
async fn the_server_tells_who_is_calling() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let (started, is_started) = tokio::sync::oneshot::channel();
    let started = std::sync::Mutex::new(Some(started));
    let stop = ranvier_core::CancellationToken::new();
    let ingress = Ranvier::http::<()>()
        .bind(address.to_string())
        .on_start(move || {
            let _ = started.lock().unwrap().take().unwrap().send(());
        })
        .bus_from_extension::<PeerAddr>()
        .get("/caller", Axon::simple::<String>("caller").then(Caller));
    let server = tokio::spawn(ingress.run_with_cancellation((), stop.clone()));
    is_started.await.unwrap();

    let stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let own_address = stream.local_addr().unwrap().to_string();
    let (mut client, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(connection);
    let request = get("/caller").body(Full::<Bytes>::default()).unwrap();
    let response = client.send_request(request).await.unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), own_address.as_bytes());

    drop(client);
    stop.cancel(ranvier_core::CancellationReason::OperatorShutdown);
    server.await.unwrap().unwrap();
}

/// Waits until the execution is cancelled.
#[derive(Clone)]
struct WaitForCancel;

#[async_trait::async_trait]
impl Transition<(), String> for WaitForCancel {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), bus: &mut Bus) -> Outcome<String, String> {
        bus.cancellation_token().cloned().unwrap().cancelled().await;
        Outcome::fault("stopped".into())
    }
}

/// A layer for some routes only: an ingress of their own as the fallback.
#[tokio::test]
async fn a_nested_ingress_has_its_own_layers_and_the_outer_deadline() {
    let marked = SetResponseHeaderLayer::overriding(
        http::HeaderName::from_static("x-nested"),
        http::HeaderValue::from_static("yes"),
    );
    let nested = Ranvier::http::<()>()
        .get("/nested/ok", say("inner"))
        .get(
            "/nested/slow",
            Axon::simple::<String>("slow").then(WaitForCancel),
        )
        .layer(marked)
        .into_raw_service(());
    let address = serve(
        Ranvier::http::<()>()
            .get("/ok", say("outer"))
            .fallback_service(nested)
            .timeout_layer(Duration::from_millis(50)),
    )
    .await;

    let outer = send(address, get("/ok")).await;
    assert_eq!(outer.body().as_ref(), b"outer");
    assert!(outer.headers().get("x-nested").is_none());
    let inner = send(address, get("/nested/ok")).await;
    assert_eq!(inner.body().as_ref(), b"inner");
    assert_eq!(inner.headers()["x-nested"], "yes");
    let slow = tokio::time::timeout(Duration::from_secs(5), send(address, get("/nested/slow")))
        .await
        .expect("the outer deadline reaches the nested route");
    assert_eq!(slow.status(), StatusCode::REQUEST_TIMEOUT);
}

#[tokio::test]
async fn query_values_are_decoded() {
    let query = QueryParams::from_query("from=2026-12-23T09%3A00&q=a+b%26c&flag&k=1&k=2");
    assert_eq!(query.get("from"), Some("2026-12-23T09:00"));
    assert_eq!(query.get("q"), Some("a b&c"));
    assert_eq!(query.get("flag"), Some(""));
    assert_eq!(query.get("k"), Some("2"));
}

fn verify(credential: &str) -> Result<IamIdentity, String> {
    match credential {
        "" => Err("missing credential".into()),
        "token-a" | "Bearer token-a" => Ok(IamIdentity::new("a")),
        "token-b" => Ok(IamIdentity::new("b")),
        _ => Err("unknown credential".into()),
    }
}

#[tokio::test]
async fn auth_guard_reads_a_cookie_and_names_its_scheme() {
    let ingress = Ranvier::http::<()>()
        .get_with_guards(
            "/cookie",
            say("in"),
            guards![AuthGuard::<()>::custom(verify).from_cookie("ACCESS")],
        )
        .get_with_guards(
            "/either",
            say("in"),
            guards![AuthGuard::<()>::custom(verify).or_cookie("ACCESS")],
        )
        .get_with_guards(
            "/static",
            say("in"),
            guards![AuthGuard::<()>::bearer(vec!["token-a".into()]).from_cookie("ACCESS")],
        )
        .get_with_guards(
            "/named",
            say("in"),
            guards![AuthGuard::<()>::custom(verify).with_security_scheme("jwt")],
        );
    let hints: Vec<_> = ingress
        .route_descriptors()
        .iter()
        .map(|route| {
            route.guard_descriptors()[0]
                .security_scheme_hint()
                .map(str::to_string)
        })
        .collect();
    let named = |name: &str| Some(name.to_string());
    assert_eq!(
        hints,
        [named("cookieAuth"), None, named("cookieAuth"), named("jwt")]
    );

    let address = serve(ingress).await;
    let cookie = "theme=dark; ACCESS=token-a";
    for path in ["/cookie", "/either", "/static"] {
        let response = send(address, get(path).header("cookie", cookie)).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    let header = |path| get(path).header("authorization", "Bearer token-a");
    assert_eq!(send(address, header("/either")).await.status(), 200);

    // A cookie guard ignores the header and sends no Bearer challenge.
    let refused = send(address, header("/cookie")).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(refused.headers().get(header::WWW_AUTHENTICATE).is_none());
    let refused = send(address, get("/named")).await;
    assert_eq!(refused.headers()[header::WWW_AUTHENTICATE], "Bearer");
}

/// Counts runs and fails the first one.
#[derive(Clone)]
struct FailsOnce(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Transition<(), String> for FailsOnce {
    type Error = String;
    type Resources = ();
    async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
        match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => Outcome::fault("not yet".into()),
            run => Outcome::next(format!("run {run}")),
        }
    }
}

#[tokio::test]
async fn idempotency_replays_success_only_within_route_and_identity() {
    let runs = Arc::new(AtomicUsize::new(0));
    let axon = || Axon::simple::<String>("once").then(FailsOnce(runs.clone()));
    let address = serve(
        Ranvier::http::<()>()
            .guard(AuthGuard::<()>::custom(verify).from_cookie("ACCESS"))
            .guard(IdempotencyGuard::<()>::ttl_5min())
            .post("/orders", axon())
            .post("/refunds", axon()),
    )
    .await;
    let post = |path: &str, user: &str| {
        send(
            address,
            get(path)
                .method(Method::POST)
                .header("cookie", format!("ACCESS=token-{user}"))
                .header("idempotency-key", "k1"),
        )
    };

    // A failure is not remembered; the retry runs and is.
    assert_eq!(post("/orders", "a").await.status(), 500);
    let first = post("/orders", "a").await;
    assert_eq!(
        (first.status().as_u16(), first.body().as_ref()),
        (200, &b"run 1"[..])
    );
    let replay = post("/orders", "a").await;
    assert_eq!(replay.body(), first.body());
    assert_eq!(replay.headers()["idempotency-replayed"], "true");
    assert_eq!(
        replay.headers()[header::CONTENT_TYPE],
        first.headers()[header::CONTENT_TYPE]
    );
    // The same key from someone else, or for something else, is a new request.
    assert_eq!(post("/orders", "b").await.body().as_ref(), b"run 2");
    assert_eq!(post("/refunds", "a").await.body().as_ref(), b"run 3");
    assert_eq!(runs.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn guards_run_before_the_body_is_parsed() {
    let calls = Arc::new(AtomicUsize::new(0));
    let address = serve(
        Ranvier::http::<()>()
            .guard(AuthGuard::<()>::bearer(vec!["token-a".into()]))
            .post_typed_json_out("/notes", note_length(&calls)),
    )
    .await;
    let broken = || Full::new(Bytes::from_static(b"{not json"));
    let post = || get("/notes").method(Method::POST);
    assert_eq!(send_body(address, post(), broken()).await.status(), 401);
    let authenticated = post().header("authorization", "Bearer token-a");
    assert_eq!(
        send_body(address, authenticated, broken()).await.status(),
        400
    );
}

#[tokio::test]
async fn the_raw_service_is_a_tower_service() {
    use tower::ServiceExt;
    let service = Ranvier::http::<()>()
        .get("/", say("ok"))
        .into_raw_service(());
    let response = service
        .oneshot(get("/").body(Full::<Bytes>::default()).unwrap())
        .await
        .unwrap();
    let content = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(content.as_ref(), b"ok");
}

#[tokio::test]
async fn head_is_answered_by_the_get_route() {
    let address = serve(
        Ranvier::http::<()>()
            .get("/ping", say("pong"))
            .post("/orders", say("made"))
            .health_endpoint("/health"),
    )
    .await;
    let full = send(address, get("/ping")).await;
    let head = send(address, get("/ping").method(Method::HEAD)).await;
    assert_eq!(head.status(), StatusCode::OK);
    assert!(head.body().is_empty());
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "4");
    assert_eq!(
        head.headers()[header::CONTENT_TYPE],
        full.headers()[header::CONTENT_TYPE]
    );
    let health = send(address, get("/health").method(Method::HEAD)).await;
    assert_eq!(health.status(), StatusCode::OK);
    assert!(health.body().is_empty());
    // Only GET routes answer it.
    let post_only = send(address, get("/orders").method(Method::HEAD)).await;
    assert_eq!(post_only.status(), StatusCode::METHOD_NOT_ALLOWED);
    let missing = send(address, get("/missing").method(Method::HEAD)).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_known_path_with_another_method_is_a_405() {
    let address = serve(
        Ranvier::http::<()>()
            .get("/orders/:id", say("read"))
            .delete("/orders/:id", say("gone"))
            .post("/orders", say("made")),
    )
    .await;
    let response = send(address, get("/orders/7").method(Method::PUT)).await;
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()[header::ALLOW], "GET, HEAD, DELETE");
    assert_eq!(
        response.body().as_ref(),
        br#"{"error":"Method Not Allowed"}"#
    );
    let response = send(address, get("/orders")).await;
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()[header::ALLOW], "POST");
    let missing = send(address, get("/missing").method(Method::PUT)).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert!(!missing.headers().contains_key(header::ALLOW));
}

#[tokio::test]
async fn a_fallback_answers_before_the_405() {
    let inner = Ranvier::http::<()>()
        .put("/orders", say("inner"))
        .into_raw_service(());
    let address = serve(
        Ranvier::http::<()>()
            .get("/orders", say("outer"))
            .fallback_service(inner),
    )
    .await;
    let inner = send(address, get("/orders").method(Method::PUT)).await;
    assert_eq!(inner.status(), StatusCode::OK);
    assert_eq!(inner.body().as_ref(), b"inner");
    assert_eq!(
        send(address, get("/orders")).await.body().as_ref(),
        b"outer"
    );

    let not_found = Axon::<(), (), String, ()>::new("not-found")
        .then_fn("not-found", |_: (), _: &mut Bus| {
            Outcome::next("nothing here".to_string())
        });
    let address = serve(
        Ranvier::http::<()>()
            .get("/orders", say("outer"))
            .fallback(not_found),
    )
    .await;
    let other_method = send(address, get("/orders").method(Method::PUT)).await;
    assert_eq!(other_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(other_method.headers()[header::ALLOW], "GET, HEAD");
    let missing = send(address, get("/missing")).await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(missing.body().as_ref(), b"nothing here");
}
