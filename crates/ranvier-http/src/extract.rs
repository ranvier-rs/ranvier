use crate::body::Unread;
use crate::{Json, Problem, Reply, Request, Response};
use http::header::CONTENT_TYPE;
use serde::de::DeserializeOwned;
use std::sync::Arc;

/// The largest body that is read, in bytes.
const BODY_LIMIT: usize = 2 << 20;

/// What a handler can have as an argument. An application implements it for its
/// own types, such as the user who asks.
pub trait FromRequest<S>: Sized + Send + 'static {
    /// Takes the value out of a request. An error is the response, and the
    /// handler is not called.
    fn from_request(
        request: &mut Request,
        state: &Arc<S>,
    ) -> impl Future<Output = Result<Self, Response>> + Send;
}

/// The resources of the application.
#[derive(Debug)]
pub struct State<S>(pub Arc<S>);

impl<S: Send + Sync + 'static> FromRequest<S> for State<S> {
    async fn from_request(_: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        Ok(Self(state.clone()))
    }
}

impl<S: Send + Sync, T: DeserializeOwned + Send + 'static> FromRequest<S> for Json<T> {
    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let kind = request.headers().get(CONTENT_TYPE);
        // Without this check a page of another site could send it: a browser
        // asks before it sends JSON there, but not before it sends a text.
        if !kind
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(is_json)
        {
            return Err(refuse(415, "the body has to be application/json"));
        }
        let body = request.body_mut().read(BODY_LIMIT).await;
        let body = body.map_err(|why| match why {
            Unread::TooLarge => refuse(413, "the body is too large"),
            Unread::Broken => refuse(400, "the body did not arrive"),
            Unread::Slow => refuse(408, "the body took too long"),
        })?;
        serde_json::from_slice(&body)
            .map(Self)
            .map_err(|error| refuse(400, format!("the body is not what is expected: {error}")))
    }
}

fn refuse(status: u16, detail: impl Into<String>) -> Response {
    Problem::new(status, detail).into_response()
}

/// `application/json` or `application/….+json`, whatever follows.
fn is_json(kind: &str) -> bool {
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let Some((kind, subtype)) = kind.split_once('/') else {
        return false;
    };
    let ends = subtype.len().checked_sub("+json".len());
    let suffix = ends.and_then(|at| subtype.get(at..));
    kind.eq_ignore_ascii_case("application")
        && (subtype.eq_ignore_ascii_case("json")
            || suffix.is_some_and(|suffix| suffix.eq_ignore_ascii_case("+json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn htt_003_what_json_is() {
        for kind in [
            "application/json",
            "Application/JSON; charset=utf-8",
            "application/merge-patch+json",
        ] {
            assert!(is_json(kind), "{kind}");
        }
        for kind in [
            "",
            "text/plain",
            "text/json",
            "application/jsonp",
            "application/é+json;",
            "application/son",
            "text/plain; application/json",
        ] {
            assert_eq!(is_json(kind), kind.contains('é'), "{kind}");
        }
    }
}
