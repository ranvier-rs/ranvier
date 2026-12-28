use crate::{Body, Response};
use http::header::CONTENT_TYPE;
use http::{HeaderValue, StatusCode};
use serde::Serialize;

/// What a handler can return.
pub trait Reply {
    /// The response it stands for.
    fn into_response(self) -> Response;
}

/// A value as JSON: the body of a request or of a response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Json<T>(pub T);

impl<T: Serialize> Reply for Json<T> {
    fn into_response(self) -> Response {
        json("application/json", &self.0)
    }
}

fn json(kind: &'static str, value: &impl Serialize) -> Response {
    match serde_json::to_vec(value) {
        Ok(text) => {
            let mut response = Response::new(Body::from(text));
            let kind = HeaderValue::from_static(kind);
            response.headers_mut().insert(CONTENT_TYPE, kind);
            response
        }
        Err(error) => {
            tracing::error!(%error, "a response cannot be written as JSON");
            Problem::new(500, "the response could not be written").into_response()
        }
    }
}

/// An error as the client gets it (RFC 9457): a status and a text for people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Problem {
    title: &'static str,
    status: u16,
    detail: String,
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
            title: code.canonical_reason().unwrap_or_default(),
            status,
            detail: detail.into(),
        }
    }

    /// The status.
    pub fn status(&self) -> u16 {
        self.status
    }
}

impl Reply for Problem {
    fn into_response(self) -> Response {
        let mut response = json("application/problem+json", &self);
        *response.status_mut() = StatusCode::from_u16(self.status).unwrap_or_default();
        response
    }
}

impl Reply for Response {
    fn into_response(self) -> Response {
        self
    }
}

impl<T: Reply, E: Reply> Reply for Result<T, E> {
    fn into_response(self) -> Response {
        match self {
            Ok(value) => value.into_response(),
            Err(error) => error.into_response(),
        }
    }
}
