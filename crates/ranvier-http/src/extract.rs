use crate::contract::{Content, Contract, TypeSchema};
use crate::params::{read_path, read_query};
use crate::{Body, BodyLimit, Json, Problem, Reply, Request, Response, Untyped};
use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{HeaderMap, Method, Uri};
use http_body_util::Limited;
use percent_encoding::percent_decode_str;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, PoisonError};

/// The largest body that is read, if no [`BodyLimit`] says another one.
const BODY_LIMIT: usize = 2 << 20;

pub(crate) fn limit(request: &Request) -> usize {
    let limit = request.extensions().get::<BodyLimit>();
    limit.map_or(BODY_LIMIT, |limit| limit.0)
}

/// What a handler can have as an argument. An application implements it for its
/// own types, such as the user who asks.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be an argument of a handler",
    note = "a type in `Json`, `Path` or `Query` implements `serde::Deserialize` and `schemars::JsonSchema`",
    note = "`State<T>` needs routes with the state `T`"
)]
pub trait FromRequest<S>: Sized + Send + 'static {
    /// Adds to the contract what it reads, and what is answered if that fails.
    fn describe(contract: &mut Contract);

    /// A copy for whoever takes the same type out of the same request once more,
    /// be it a policy or an argument. By default there is none, and it is taken
    /// anew.
    ///
    /// Give one for the user who asks: then they are looked up once, and all parts
    /// of a request see the same rights.
    fn keep(&self) -> Option<Self> {
        None
    }

    /// Takes the value out of a request. An error is the response, and the
    /// handler is not called.
    fn from_request(
        request: &mut Request,
        state: &Arc<S>,
    ) -> impl Future<Output = Result<Self, Response>> + Send;

    /// What was [kept](Self::keep), or else [`from_request`](Self::from_request).
    /// This is what a policy calls. It is not meant to be implemented.
    fn take(
        request: &mut Request,
        state: &Arc<S>,
    ) -> impl Future<Output = Result<Self, Response>> + Send
    where
        S: Send + Sync,
    {
        async {
            if let Some(Kept(kept)) = request.extensions().get::<Kept<Self>>() {
                let kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(value) = kept.keep() {
                    return Ok(value);
                }
            }
            let value = Self::from_request(request, state).await?;
            if let Some(copy) = value.keep() {
                let copy = Kept(Arc::new(Mutex::new(copy)));
                request.extensions_mut().insert(copy);
            }
            Ok(value)
        }
    }
}

struct Kept<G>(Arc<Mutex<G>>);

impl<G> Clone for Kept<G> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// The resources of the application.
#[derive(Debug)]
pub struct State<S>(pub Arc<S>);

impl<S: Send + Sync + 'static> FromRequest<S> for State<S> {
    fn describe(_: &mut Contract) {}

    async fn from_request(_: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        Ok(Self(state.clone()))
    }
}

impl<S: Send + Sync, T> FromRequest<S> for Json<T>
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    fn describe(contract: &mut Contract) {
        reads_json(contract, Some(TypeSchema::read::<T>()));
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        read_json(request).await.map(Self)
    }
}

/// The contract says only that it is JSON.
impl<S: Send + Sync, T: DeserializeOwned + Send + 'static> FromRequest<S> for Untyped<T> {
    fn describe(contract: &mut Contract) {
        reads_json(contract, None);
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        read_json(request).await.map(Self)
    }
}

fn reads_json(contract: &mut Contract, schema: Option<TypeSchema>) {
    contract.reads(Content::new("application/json", schema));
    contract.refuses(400, "the body is not what is expected");
    crate::BodyError::describe(contract);
    contract.refuses(415, "the body is not JSON");
}

async fn read_json<T: DeserializeOwned>(request: &mut Request) -> Result<T, Response> {
    let kind = request.headers().get(CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok());
    // Without this check a page of another site could send it: a browser asks
    // before it sends JSON there, but not before it sends a text.
    if !kind.is_some_and(is_json) {
        return Err(refuse(415, "the body has to be application/json"));
    }
    let limit = limit(request);
    let body = request.body_mut().read(limit).await;
    serde_json::from_slice(&body.map_err(Reply::into_response)?)
        .map_err(|error| refuse(400, format!("the body is not what is expected: {error}")))
}

/// The parameters of the path.
///
/// `T` is an object with their names, or a tuple in their order, or the value
/// itself if there is only one: `Path(id): Path<u32>` for `/orders/{id}`. What does
/// not fit is a 400.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Path<T>(pub T);

/// The parameters of a path with their names, as they were sent.
#[derive(Clone)]
pub(crate) struct Found(pub(crate) Arc<[(String, String)]>);

impl<S: Send + Sync, T> FromRequest<S> for Path<T>
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    fn describe(contract: &mut Contract) {
        contract.path_params.push(TypeSchema::read::<T>());
        contract.refuses(400, "a parameter of the path is not what is expected");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let found = request.extensions().get::<Found>();
        let pairs = found.iter().flat_map(|found| found.0.iter());
        let pairs = pairs.map(|(name, value)| {
            let value = percent_decode_str(value).decode_utf8();
            let value = value.map_err(|_| refuse(400, "the path is not UTF-8"))?;
            Ok((name.into(), value))
        });
        read_path(pairs.collect::<Result<_, Response>>()?)
            .map(Self)
            .map_err(|error| refuse(400, format!("the path is not what is expected: {error}")))
    }
}

/// The query, as an object with the names in it.
///
/// A name that is there several times fills a list. An empty value is nothing for
/// an `Option`. What does not fit is a 400. The fields of `#[serde(flatten)]` have to
/// be texts: whether `7` is meant as a number is not known there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Query<T>(pub T);

impl<S: Send + Sync, T> FromRequest<S> for Query<T>
where
    T: DeserializeOwned + JsonSchema + Send + 'static,
{
    fn describe(contract: &mut Contract) {
        contract.query_params.push(TypeSchema::read::<T>());
        contract.refuses(400, "the query is not what is expected");
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        read_query(request.uri().query().unwrap_or_default())
            .map(Self)
            .map_err(|error| refuse(400, format!("the query is not what is expected: {error}")))
    }
}

/// Which part of a list is asked for: `?limit=20&after=…`. The answer is a
/// [`Page`](crate::Page).
///
/// `MAX` is the largest part there is: whoever asks for more gets that many. So
/// there is no list without an end.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PageQuery<const MAX: u32 = 500> {
    /// The [`next`](crate::Page::next) of the page before, as it was.
    pub after: Option<String>,
    /// How many there should be, from 1 to `MAX`. 50 if nobody has said it.
    pub limit: u32,
}

#[derive(serde::Deserialize, JsonSchema)]
#[schemars(rename = "PageQuery")]
struct PageParams {
    /// The `next` of the page before.
    after: Option<String>,
    /// How many there should be. There may be fewer.
    limit: Option<u32>,
}

impl<S: Send + Sync, const MAX: u32> FromRequest<S> for PageQuery<MAX> {
    fn describe(contract: &mut Contract) {
        <Query<PageParams> as FromRequest<S>>::describe(contract);
        let read = contract.query_params.last_mut();
        if let Some(limit) = read.and_then(|it| it.schema.pointer_mut("/properties/limit")) {
            limit["minimum"] = 1.into();
            limit["maximum"] = MAX.into();
            limit["default"] = 50.min(MAX).into();
        }
    }

    async fn from_request(request: &mut Request, state: &Arc<S>) -> Result<Self, Response> {
        let Query(PageParams { after, limit }) = Query::from_request(request, state).await?;
        Ok(Self {
            after,
            limit: limit.unwrap_or(50).min(MAX).max(1),
        })
    }
}

/// What a layer has put into the [extensions](http::Extensions) of the request,
/// such as a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extension<T>(pub T);

impl<S: Send + Sync, T: Clone + Send + Sync + 'static> FromRequest<S> for Extension<T> {
    fn describe(_: &mut Contract) {}

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let value = request.extensions().get::<T>().cloned();
        value.map(Self).ok_or_else(|| {
            let missing = std::any::type_name::<T>();
            tracing::error!(missing, "no layer has put this into the request");
            refuse(500, "something went wrong")
        })
    }
}

/// The body as it is, whatever it is, up to 2 MiB or the [`BodyLimit`].
impl<S: Send + Sync> FromRequest<S> for Bytes {
    fn describe(contract: &mut Contract) {
        contract.reads(Content::new("application/octet-stream", None));
        crate::BodyError::describe(contract);
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let limit = limit(request);
        let body = request.body_mut().read(limit).await;
        body.map_err(Reply::into_response)
    }
}

/// The body while it arrives. It has no limit but that of a [`BodyLimit`].
impl<S: Send + Sync> FromRequest<S> for Body {
    fn describe(contract: &mut Contract) {
        contract.reads(Content::new("application/octet-stream", None));
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        let body = std::mem::take(request.body_mut());
        let limit = request.extensions().get::<BodyLimit>();
        Ok(match limit {
            Some(limit) => Self::new(Limited::new(body, limit.0)),
            None => body,
        })
    }
}

macro_rules! copied {
    ($($part:ident $of:ident)*) => {$(
        impl<S: Send + Sync> FromRequest<S> for $part {
            fn describe(_: &mut Contract) {}

            async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
                Ok(request.$of().clone())
            }
        }
    )*};
}
copied!(HeaderMap headers Method method Uri uri);

pub(crate) fn refuse(status: u16, detail: impl Into<String>) -> Response {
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
