use crate::contract::{Answer, Content, Contract, Header, TypeSchema};
use crate::{Body, Response};
use http::header::{CONTENT_TYPE, HeaderMap, LOCATION};
use http::{HeaderValue, StatusCode};
use schemars::JsonSchema;
use serde::Serialize;

/// What a handler can return.
#[diagnostic::on_unimplemented(
    message = "a handler cannot return `{Self}`",
    note = "a type in `Json` implements `serde::Serialize` and `schemars::JsonSchema`; in `Untyped` the first is enough"
)]
pub trait Reply {
    /// Adds to the contract what it can be.
    fn describe(contract: &mut Contract);

    /// The response it stands for.
    fn into_response(self) -> Response;
}

/// A value as JSON: the body of a request or of a response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Json<T>(pub T);

impl<T: Serialize + JsonSchema> Reply for Json<T> {
    fn describe(contract: &mut Contract) {
        contract.answers(with_json::<T>(200, "it worked"));
    }

    fn into_response(self) -> Response {
        json("application/json", &self.0)
    }
}

fn with_json<T: JsonSchema>(status: u16, description: &str) -> Answer {
    Answer::new(status, description).content(Content::json(TypeSchema::written::<T>()))
}

/// A value as JSON, as [`Json`], whose type is not in the contract. It needs no
/// `JsonSchema`, for example because it is the type of another crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Untyped<T>(pub T);

impl<T: Serialize> Reply for Untyped<T> {
    fn describe(contract: &mut Contract) {
        let content = Content::new("application/json", None);
        contract.answers(Answer::new(200, "it worked").content(content));
    }

    fn into_response(self) -> Response {
        json("application/json", &self.0)
    }
}

/// 201: something is there now that was not there before, and this is it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Created<T> {
    value: T,
    location: Option<String>,
}

impl<T> Created<T> {
    /// The new thing.
    pub fn new(value: T) -> Self {
        let location = None;
        Self { value, location }
    }

    /// Where to ask for it, such as `/orders/7`. It is in the header `location`.
    #[must_use]
    pub fn at(self, location: impl Into<String>) -> Self {
        Self {
            location: Some(location.into()),
            ..self
        }
    }
}

impl<T: Serialize + JsonSchema> Reply for Created<T> {
    fn describe(contract: &mut Contract) {
        let location = Header::new(LOCATION, "where it is");
        contract.answers(with_json::<T>(201, "it was created").header(location));
    }

    fn into_response(self) -> Response {
        let mut response = json("application/json", &self.value);
        if response.status() == StatusCode::OK {
            *response.status_mut() = StatusCode::CREATED;
            if let Some(location) = self.location {
                return at(response, &location);
            }
        }
        response
    }
}

/// With a header `location`.
fn at(mut response: Response, location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(location) => {
            response.headers_mut().insert(LOCATION, location);
            response
        }
        Err(_) => {
            tracing::error!("a location cannot be written as a header");
            Problem::new(500, "the response could not be written").into_response()
        }
    }
}

/// 204: it was done, and there is nothing to say about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoContent;

impl Reply for NoContent {
    fn describe(contract: &mut Contract) {
        contract.answers(Answer::new(204, "it was done"));
    }

    fn into_response(self) -> Response {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        response
    }
}

/// Another reply with another status, such as `Status<202, Json<Accepted>>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status<const CODE: u16, R>(pub R);

impl<const CODE: u16, R: Reply> Reply for Status<CODE, R> {
    /// # Panics
    ///
    /// If `CODE` is not a status of HTTP, or `R` has a body and an answer with this status has
    /// none, such as a 204.
    fn describe(contract: &mut Contract) {
        let mut own = Contract::default();
        R::describe(&mut own);
        for mut answer in own.answers {
            if answer.status.is_some_and(|status| status.is_success()) {
                let status = Answer::new(CODE, "").status;
                let reason = status.and_then(|status| status.canonical_reason());
                answer.description = reason.unwrap_or_default().to_owned();
                let has_none = CODE < 200 || matches!(CODE, 204 | 205 | 304);
                assert!(
                    !has_none || answer.contents.is_empty(),
                    "an answer with the status {CODE} has no body"
                );
                answer.status = status;
            }
            contract.answers(answer);
        }
    }

    /// A reply that has become an error, as one that cannot be written, stays one.
    fn into_response(self) -> Response {
        let mut response = self.0.into_response();
        if response.status().is_success() {
            *response.status_mut() = StatusCode::from_u16(CODE).unwrap_or_default();
        }
        response
    }
}

/// A part of a list, for a [`PageQuery`](crate::PageQuery).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
// Clients see `BookPage`: pages of other things are other types.
#[schemars(rename = "{T}Page", description = "A part of a list.")]
pub struct Page<T> {
    /// What is in this part.
    pub items: Vec<T>,
    /// Where the next part begins: the `after` of the next request. Nothing if
    /// this is the last one.
    pub next: Option<String>,
}

impl<T: Serialize + JsonSchema> Reply for Page<T> {
    fn describe(contract: &mut Contract) {
        contract.answers(with_json::<Self>(200, "a part of the list"));
    }

    fn into_response(self) -> Response {
        json("application/json", &self)
    }
}

/// A page for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Html<T>(pub T);

impl<T: Into<Body>> Reply for Html<T> {
    fn describe(contract: &mut Contract) {
        contract.answers(Answer::new(200, "a page").content(Content::new("text/html", None)));
    }

    fn into_response(self) -> Response {
        of_type("text/html; charset=utf-8", self.0)
    }
}

macro_rules! text {
    ($($text:ty)*) => {$(
        /// A plain text.
        impl Reply for $text {
            fn describe(contract: &mut Contract) {
                let content = Content::new("text/plain", None);
                contract.answers(Answer::new(200, "a text").content(content));
            }

            fn into_response(self) -> Response {
                of_type("text/plain; charset=utf-8", self)
            }
        }
    )*};
}
text!(String &'static str);

/// Another place. Do not make it of what a client has sent: a link to your site
/// would lead to any other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect<const CODE: u16 = 303>(String);

impl Redirect {
    /// 303: ask for this one with `GET`, for example after a form was sent.
    pub fn to(location: impl Into<String>) -> Self {
        Self(location.into())
    }
}

impl Redirect<307> {
    /// 307: send the same request there, this time.
    pub fn temporary(location: impl Into<String>) -> Self {
        Self(location.into())
    }
}

impl Redirect<308> {
    /// 308: send the same request there, from now on.
    pub fn permanent(location: impl Into<String>) -> Self {
        Self(location.into())
    }
}

impl<const CODE: u16> Reply for Redirect<CODE> {
    fn describe(contract: &mut Contract) {
        let location = Header::new(LOCATION, "where to go").required();
        contract.answers(Answer::new(CODE, "it is somewhere else").header(location));
    }

    fn into_response(self) -> Response {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::from_u16(CODE).unwrap_or_default();
        at(response, &self.0)
    }
}

/// A reply with more headers. One of the same name replaces that of the reply. The
/// contract does not say them.
impl<R: Reply> Reply for (HeaderMap, R) {
    fn describe(contract: &mut Contract) {
        R::describe(contract);
    }

    fn into_response(self) -> Response {
        let mut response = self.1.into_response();
        response.headers_mut().extend(self.0);
        response
    }
}

fn of_type(kind: &'static str, body: impl Into<Body>) -> Response {
    let mut response = Response::new(body.into());
    let kind = HeaderValue::from_static(kind);
    response.headers_mut().insert(CONTENT_TYPE, kind);
    response
}

fn json(kind: &'static str, value: &impl Serialize) -> Response {
    match serde_json::to_vec(value) {
        Ok(text) => of_type(kind, text),
        Err(error) => {
            tracing::error!(%error, "a response cannot be written as JSON");
            Problem::new(500, "the response could not be written").into_response()
        }
    }
}

/// An error as the client gets it (RFC 9457): a status and a text for people.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct Problem {
    /// What programs tell the problem by, if the status is not enough.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    /// The name of the status.
    title: &'static str,
    /// The status.
    status: u16,
    /// What went wrong, for people.
    detail: String,
    #[serde(flatten)]
    more: serde_json::Map<String, serde_json::Value>,
}

impl Problem {
    /// The client can read `detail`.
    ///
    /// # Panics
    ///
    /// If `status` is not that of an error: 400 to 599.
    pub fn new(status: u16, detail: impl Into<String>) -> Self {
        let code = StatusCode::from_u16(status).ok();
        let code = code.filter(|code| code.is_client_error() || code.is_server_error());
        let code = code.unwrap_or_else(|| panic!("{status} is not the status of an error"));
        Self {
            kind: None,
            title: code.canonical_reason().unwrap_or_default(),
            status,
            detail: detail.into(),
            more: serde_json::Map::new(),
        }
    }

    /// What programs tell it by: a URI, such as `/problems/sold-out`. It is `type`
    /// in the answer.
    #[must_use]
    pub fn kind(self, uri: impl Into<String>) -> Self {
        Self {
            kind: Some(uri.into()),
            ..self
        }
    }

    /// Something more for programs, such as what is left.
    ///
    /// # Panics
    ///
    /// If the name is `type`, `title`, `status` or `detail`.
    #[must_use]
    pub fn with(mut self, name: &str, value: impl Into<serde_json::Value>) -> Self {
        let is_taken = matches!(name, "type" | "title" | "status" | "detail");
        assert!(!is_taken, "a problem has a {name} already");
        self.more.insert(name.to_owned(), value.into());
        self
    }

    /// The status.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// What went wrong, for people.
    ///
    /// The problem is also among the extensions of the response. So a layer can write all errors
    /// in another form, also those of the library, if the clients of an application expect one.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl Reply for Problem {
    fn describe(contract: &mut Contract) {
        contract.fails();
    }

    fn into_response(self) -> Response {
        let mut response = json("application/problem+json", &self);
        *response.status_mut() = StatusCode::from_u16(self.status).unwrap_or_default();
        response.extensions_mut().insert(self);
        response
    }
}

/// Nobody knows what it is: the contract does not say it.
impl Reply for Response {
    fn describe(_: &mut Contract) {}

    fn into_response(self) -> Response {
        self
    }
}

impl<T: Reply, E: Reply> Reply for Result<T, E> {
    fn describe(contract: &mut Contract) {
        T::describe(contract);
        E::describe(contract);
    }

    fn into_response(self) -> Response {
        match self {
            Ok(value) => value.into_response(),
            Err(error) => error.into_response(),
        }
    }
}
