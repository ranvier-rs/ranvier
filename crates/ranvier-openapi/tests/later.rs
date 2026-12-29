//! What 0.61 will bring has to be possible with the public API of 0.60, and to be in the
//! documents: then it only adds to it. This is a sketch of each, and an application that uses them
//! all. A limit of requests is in `ranvier-http`, in `tests/limit.rs`.
#![allow(clippy::unwrap_used)]

use futures_util::{SinkExt as _, StreamExt as _};
use ranvier_http::{
    Answer, Body, BodyLimit, Content, Contract, FromRequest, Header, Json, NoContent, Problem,
    Reply, Request, Response, Routes, SecurityScheme, Server, State, Stopping, TypeSchema,
};
use ranvier_http::{http, http::header};
use ranvier_openapi::OpenApi;
use schemars::JsonSchema;
use serde::Serialize;
use std::marker::PhantomData;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::{Error, Message};

fn text(request: &Request, name: header::HeaderName) -> &str {
    let value = request.headers().get(name);
    value
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// A form with files. `T` is only for the document.
struct Multipart<T>(multer::Multipart<'static>, PhantomData<fn() -> T>);

impl<S: Send + Sync, T: JsonSchema + 'static> FromRequest<S> for Multipart<T> {
    fn describe(contract: &mut Contract) {
        let form = TypeSchema::read::<T>();
        contract.reads(Content::new("multipart/form-data", Some(form)));
        contract.refuses(413, "the form is too large");
        contract.refuses(415, "it is not a form");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let boundary = multer::parse_boundary(text(request, header::CONTENT_TYPE))
            .map_err(|_| Problem::new(415, "it is not a form").into_response())?;
        let limit = request.extensions().get::<BodyLimit>();
        let limit = limit.map_or(1 << 20, |limit| limit.0 as u64);
        let limits = multer::SizeLimit::new().whole_stream(limit);
        let body = std::mem::take(request.body_mut());
        let form = multer::Multipart::with_constraints(
            http_body_util::BodyDataStream::new(body),
            boundary,
            multer::Constraints::new().size_limit(limits),
        );
        Ok(Self(form, PhantomData))
    }
}

/// A connection of its own, for a WebSocket.
struct Upgrade {
    connection: hyper::upgrade::OnUpgrade,
    accept: String,
    stopping: Stopping,
}

type Socket = WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>;

struct Switching(Response);

impl<S: Send + Sync> FromRequest<S> for Upgrade {
    fn describe(contract: &mut Contract) {
        contract.refuses(403, "a page of another site");
        contract.refuses(426, "it is only for WebSockets");
    }

    async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        let key = text(request, header::SEC_WEBSOCKET_KEY).to_owned();
        if key.is_empty() || !text(request, header::UPGRADE).eq_ignore_ascii_case("websocket") {
            return Err(Problem::new(426, "it is only for WebSockets").into_response());
        }
        // A browser lets every page open one, with the cookies of this site.
        let from = text(request, header::ORIGIN);
        let from = from.split_once("://").map(|(_, host)| host);
        if from.is_some_and(|from| from != text(request, header::HOST)) {
            return Err(Problem::new(403, "a page of another site").into_response());
        }
        Ok(Self {
            stopping: Stopping::take(request, state).await?,
            connection: hyper::upgrade::on(request),
            accept: derive_accept_key(key.as_bytes()),
        })
    }
}

impl Upgrade {
    fn run<F: Future<Output = ()> + Send>(
        self,
        work: impl FnOnce(Socket, Stopping) -> F + Send + 'static,
    ) -> Switching {
        tokio::spawn(async move {
            if let Ok(connection) = self.connection.await {
                let connection = hyper_util::rt::TokioIo::new(connection);
                let socket = WebSocketStream::from_raw_socket(connection, Role::Server, None);
                work(socket.await, self.stopping).await;
            }
        });
        let response = http::Response::builder()
            .status(101)
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket")
            .header(header::SEC_WEBSOCKET_ACCEPT, self.accept);
        Switching(response.body(Body::empty()).unwrap())
    }
}

impl Reply for Switching {
    fn describe(contract: &mut Contract) {
        contract.answers(Answer::new(101, "a WebSocket"));
    }

    fn into_response(self) -> Response {
        self.0
    }
}

/// An answer that says which state of the thing it shows.
struct Tagged<R>(String, R);

impl<R: Reply> Reply for Tagged<R> {
    fn describe(contract: &mut Contract) {
        let mut own = Contract::default();
        R::describe(&mut own);
        for answer in own.answers {
            let tag = Header::new(header::ETAG, "the state of the thing").required();
            contract.answers(answer.header(tag));
        }
    }

    fn into_response(self) -> Response {
        let mut response = self.1.into_response();
        let tag = http::HeaderValue::try_from(format!("\"{}\"", self.0)).unwrap();
        response.headers_mut().insert(header::ETAG, tag);
        response
    }
}

/// The state that the client has.
struct IfNoneMatch(String);

struct NotModified;

impl<S: Send + Sync> FromRequest<S> for IfNoneMatch {
    fn describe(contract: &mut Contract) {
        let header = Header::new(header::IF_NONE_MATCH, "the state you have");
        contract.headers.push(header);
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        Ok(Self(text(request, header::IF_NONE_MATCH).to_owned()))
    }
}

impl Reply for NotModified {
    fn describe(contract: &mut Contract) {
        contract.answers(Answer::new(304, "you have it already"));
    }

    fn into_response(self) -> Response {
        let response = http::Response::builder().status(304);
        response.body(Body::empty()).unwrap()
    }
}

/// The state that the client wants to change, and no other.
struct IfMatch(String);

impl<S: Send + Sync> FromRequest<S> for IfMatch {
    fn describe(contract: &mut Contract) {
        let header = Header::new(header::IF_MATCH, "the state you change");
        contract.headers.push(header.required());
        contract.refuses(412, "somebody has changed it");
        contract.refuses(428, "`if-match` has to say what you change");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        match text(request, header::IF_MATCH) {
            "" => Err(Problem::new(428, "`if-match` has to say what you change").into_response()),
            tag => Ok(Self(tag.to_owned())),
        }
    }
}

impl IfMatch {
    fn is(&self, tag: &str) -> Result<(), Problem> {
        match self.0.trim_matches('"') == tag {
            true => Ok(()),
            false => Err(Problem::new(412, "somebody has changed it")),
        }
    }
}

/// Whoever a token speaks for. The state knows how to read one.
#[derive(Clone)]
struct Bearer<C>(C);

trait Reads<C>: Send + Sync {
    fn read(&self, token: &str) -> impl Future<Output = Option<C>> + Send;
}

impl<S: Reads<C>, C: Clone + Send + 'static> FromRequest<S> for Bearer<C> {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::bearer()]);
        let header = Header::new(header::WWW_AUTHENTICATE, "what is missing");
        contract.answers(Answer::new(401, "").header(header));
    }

    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }

    async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        let token = text(request, header::AUTHORIZATION).strip_prefix("Bearer ");
        let token = token.unwrap_or_default().to_owned();
        state.read(&token).await.map(Self).ok_or_else(|| {
            let mut response = Problem::new(401, "nobody has said who asks").into_response();
            let how = http::HeaderValue::from_static("Bearer");
            response.headers_mut().insert(header::WWW_AUTHENTICATE, how);
            response
        })
    }
}

#[derive(Clone)]
struct User(String);

#[derive(Default)]
struct App {
    name: Mutex<String>,
}

impl Reads<User> for App {
    async fn read(&self, token: &str) -> Option<User> {
        token.strip_prefix("user-").map(|it| User(it.to_owned()))
    }
}

#[derive(JsonSchema)]
#[allow(dead_code)]
struct Photo {
    title: String,
    #[schemars(extend("format" = "binary"))]
    file: String,
}

#[derive(Serialize, JsonSchema)]
struct Uploaded {
    by: String,
    bytes: Vec<usize>,
}

async fn upload(
    Bearer(user): Bearer<User>,
    Multipart(mut form, _): Multipart<Photo>,
) -> Result<Json<Uploaded>, Problem> {
    let too_large = |error: multer::Error| Problem::new(413, error.to_string());
    let mut bytes = Vec::new();
    while let Some(part) = form.next_field().await.map_err(too_large)? {
        bytes.push(part.bytes().await.map_err(too_large)?.len());
    }
    Ok(Json(Uploaded { by: user.0, bytes }))
}

async fn name(
    State(app): State<App>,
    IfNoneMatch(known): IfNoneMatch,
) -> Result<Tagged<Json<String>>, NotModified> {
    let name = app.name.lock().unwrap().clone();
    match known == format!("\"{name}\"") {
        true => Err(NotModified),
        false => Ok(Tagged(name.clone(), Json(name))),
    }
}

async fn rename(
    State(app): State<App>,
    asked: IfMatch,
    Json(new): Json<String>,
) -> Result<NoContent, Problem> {
    let mut name = app.name.lock().unwrap();
    asked.is(&name)?;
    *name = new;
    Ok(NoContent)
}

async fn talk(upgrade: Upgrade) -> Switching {
    upgrade.run(async |mut socket, stopping| {
        loop {
            tokio::select! {
                Some(Ok(message)) = socket.next() => match message.is_text() {
                    true => socket.send(message).await.unwrap(),
                    false => break,
                },
                () = stopping.begins() => break,
                else => break,
            }
        }
        _ = socket.send(Message::text("goodbye")).await;
        _ = socket.close(None).await;
    })
}

fn routes() -> Routes<App> {
    Routes::new()
        .post("/photos", upload)
        .get("/name", name)
        .put("/name", rename)
        .get("/talk", talk)
        .policy(BodyLimit(1000))
}

#[test]
fn all_of_it_is_in_the_document() {
    let document = OpenApi::new("Later", "1").document(&routes().contracts());
    let document = document.unwrap();
    let paths = &document.value()["paths"];
    let statuses = |operation: &serde_json::Value| {
        let answers = operation["responses"].as_object().unwrap();
        answers.keys().cloned().collect::<Vec<_>>().join(" ")
    };
    let photos = &paths["/photos"]["post"];
    let form = &photos["requestBody"]["content"]["multipart/form-data"]["schema"];
    assert_eq!(form["$ref"], "#/components/schemas/Photo");
    let photo = &document.value()["components"]["schemas"]["Photo"];
    assert_eq!(photo["properties"]["file"]["format"], "binary");
    assert_eq!(photos["security"][0]["bearer"], serde_json::json!([]));
    assert!(photos["responses"]["401"]["headers"]["www-authenticate"].is_object());
    assert_eq!(statuses(photos), "200 401 413 415 default");
    let name = &paths["/name"];
    assert_eq!(statuses(&name["get"]), "200 304");
    assert!(name["get"]["responses"]["200"]["headers"]["etag"].is_object());
    assert_eq!(
        statuses(&name["put"]),
        "204 400 408 412 413 415 428 default"
    );
    assert_eq!(name["put"]["parameters"][0]["required"], true);
    assert_eq!(statuses(&paths["/talk"]["get"]), "101 403 426");
}

#[tokio::test]
async fn forms_states_and_tokens() {
    let at = routes().with_state(Arc::default());
    let ask = async |what: &str, headers: &[(&str, &str)], body: String| {
        let (method, path) = what.split_once(' ').unwrap();
        let mut request = http::Request::builder().method(method).uri(path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut answer = at.ask(request.body(Body::from(body)).unwrap()).await;
        let read = answer.body_mut().read(10_000).await.unwrap();
        (answer, String::from_utf8(read.to_vec()).unwrap())
    };
    let form = |size| {
        let file = "x".repeat(size);
        let part = "content-disposition: form-data; name=";
        format!("--b\r\n{part}\"title\"\r\n\r\nsea\r\n--b\r\n{part}\"file\"\r\n\r\n{file}\r\n--b--")
    };
    let kind = ("content-type", "multipart/form-data; boundary=b");
    let who = ("authorization", "Bearer user-ann");
    let (answer, said) = ask("POST /photos", &[kind, who], form(5)).await;
    assert_eq!(
        (answer.status().as_u16(), &*said),
        (200, r#"{"by":"ann","bytes":[3,5]}"#)
    );
    assert_eq!(
        ask("POST /photos", &[kind, who], form(2000))
            .await
            .0
            .status(),
        413
    );
    assert_eq!(ask("POST /photos", &[who], form(5)).await.0.status(), 415);
    let (answer, _) = ask("POST /photos", &[kind], form(5)).await;
    assert_eq!(
        (
            answer.status().as_u16(),
            &answer.headers()["www-authenticate"]
        ),
        (401, &"Bearer".parse().unwrap())
    );

    let json = ("content-type", "application/json");
    let (answer, _) = ask("GET /name", &[], String::new()).await;
    assert_eq!(answer.status(), 200);
    let tag = answer.headers()["etag"].to_str().unwrap().to_owned();
    let new = || "\"new\"".to_owned();
    assert_eq!(ask("PUT /name", &[json], new()).await.0.status(), 428);
    for status in [204, 412] {
        let (answer, _) = ask("PUT /name", &[json, ("if-match", &tag)], new()).await;
        assert_eq!(answer.status(), status);
    }
    assert_eq!(
        ask("GET /name", &[("if-none-match", "\"new\"")], String::new())
            .await
            .0
            .status(),
        304
    );
}

#[tokio::test]
async fn a_websocket_is_told_that_the_server_stops() {
    let server = Server::bind(([127, 0, 0, 1], 0), routes().with_state(Arc::default())).unwrap();
    let address = server.address();
    let stop = Arc::new(tokio::sync::Notify::new());
    let stopped = stop.clone();
    let server = tokio::spawn(server.run(async move { stopped.notified().await }));
    let connect = async |origin: &str| {
        let stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let request = http::Request::get(format!("ws://{address}/talk"))
            .header("host", address.to_string())
            .header("origin", origin)
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==");
        tokio_tungstenite::client_async(request.body(()).unwrap(), stream).await
    };
    let refused = connect("https://elsewhere.example.com").await.unwrap_err();
    assert!(matches!(refused, Error::Http(answer) if answer.status() == 403));
    let (mut socket, answer) = connect(&format!("http://{address}")).await.unwrap();
    assert_eq!(answer.status(), 101);
    socket.send(Message::text("hello")).await.unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::text("hello")
    );
    stop.notify_one();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::text("goodbye")
    );
    assert!(socket.next().await.unwrap().unwrap().is_close());
    drop(socket);
    let ended = tokio::time::timeout(Duration::from_secs(5), server).await;
    ended.unwrap().unwrap().unwrap();
}
