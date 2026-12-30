use crate::contract::{Answer, Contract, Header};
use crate::{Body, FromRequest, Problem, Reply, Request, Response};
use http::header::{
    CACHE_CONTROL, CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    ETAG, IF_MATCH, IF_NONE_MATCH,
};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

/// What cannot be in a tag, and what says that something is escaped.
const ESCAPED: &AsciiSet = &CONTROLS.add(b' ').add(b'"').add(b'%');

const CHANGED: &str = "it is not any more as you have seen it";
const NOT_SAID: &str = "say in `if-match` what you have seen: the `etag` that came with it";
const NO_TAG: &str = "`if-match` has to be one `etag`";

/// Which state of a thing an answer shows, for the header `etag`.
///
/// It goes before the reply: `(ETag::of(order.version), Json(order))`. A client that asks again
/// and has this state already gets a 304 without a body, which browsers do by themselves. One that
/// wants to change the thing says with it what it has seen, see [`IfMatch`].
///
/// Unless the reply says something else in `cache-control`, it can be kept by whoever has asked,
/// who has to ask each time whether it is still so.
///
/// ```
/// use ranvier_http::{ETag, Json, Path, Problem};
///
/// # #[derive(serde::Serialize, schemars::JsonSchema)]
/// # struct Order { version: i64 }
/// # async fn find(_: u32) -> Option<Order> { None }
/// async fn show(Path(id): Path<u32>) -> Result<(ETag, Json<Order>), Problem> {
///     let order = find(id).await.ok_or_else(|| Problem::new(404, "there is no such order"))?;
///     Ok((ETag::of(order.version), Json(order)))
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ETag(String);

impl ETag {
    /// The version of the thing: a number that each change raises, or the time of the last one
    /// if there cannot be two at the same. If the answer shows more than the thing, such as the
    /// name of its owner, a change of that has to raise it too.
    pub fn of(version: impl fmt::Display) -> Self {
        Self(utf8_percent_encode(&version.to_string(), ESCAPED).to_string())
    }

    /// For something without a version: everything that it is written as, as a hash. In what
    /// order a map has its entries does not matter. For a list it does, so do not give it a
    /// `HashSet`, which has another order each time: a `BTreeSet` has always the same.
    pub fn of_value(value: &impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(mut value) => {
                value.sort_all_objects();
                let hash = Sha256::digest(value.to_string());
                Self(hash[..16].iter().map(|it| format!("{it:02x}")).collect())
            }
            // It cannot be an answer either. Nothing is the same as this.
            Err(_) => Self(uuid::Uuid::new_v4().to_string()),
        }
    }
}

impl<R: Reply> Reply for (ETag, R) {
    fn describe(contract: &mut Contract) {
        let mut own = Contract::default();
        R::describe(&mut own);
        for mut answer in own.answers {
            if answer.status.is_some_and(|status| status.is_success()) {
                answer = answer.header(Header::new(ETAG, "which state it is").required());
            }
            contract.answers(answer);
        }
    }

    /// An error is no state.
    fn into_response(self) -> Response {
        let (ETag(tag), reply) = self;
        let mut response = reply.into_response();
        if response.status().is_success()
            && let Ok(tag) = HeaderValue::try_from(format!("\"{tag}\""))
        {
            let headers = response.headers_mut();
            headers.insert(ETAG, tag);
            let ask = HeaderValue::from_static("private, no-cache");
            headers.entry(CACHE_CONTROL).or_insert(ask);
        }
        response
    }
}

/// What is between the quotes of each tag in a line, or nothing if it is no list of them.
fn tags(line: &HeaderValue) -> Option<Vec<&str>> {
    let mut rest = line.to_str().ok()?;
    let mut found = Vec::new();
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        if rest.is_empty() {
            return Some(found);
        }
        // A proxy that compresses says with this that the bytes are others. The state is not.
        rest = rest.strip_prefix("W/").unwrap_or(rest).strip_prefix('"')?;
        let (tag, after) = rest.split_once('"')?;
        found.push(tag);
        rest = after;
    }
}

/// The states that the client has, if it only wants another one.
pub(crate) struct Known(Vec<HeaderValue>);

impl Known {
    pub(crate) fn of(request: &Request) -> Self {
        let reads = [Method::GET, Method::HEAD].contains(request.method());
        let lines = request.headers().get_all(IF_NONE_MATCH);
        Self(lines.into_iter().filter(|_| reads).cloned().collect())
    }

    /// Every route that shows a state answers a 304 too.
    pub(crate) fn describe(contract: &mut Contract) {
        let shows_state = |answer: &Answer| {
            let is_whole = answer.status == Some(StatusCode::OK);
            is_whole && answer.headers.iter().any(|header| header.name == ETAG)
        };
        let reads = contract.method.as_ref().is_none_or(|it| it == Method::GET);
        if !reads || !contract.answers.iter().any(shows_state) {
            return;
        }
        let tag = Header::new(ETAG, "which state it is").required();
        contract.answers(Answer::new(304, "it is as you have it").header(tag));
        if contract.headers.iter().all(|it| it.name != IF_NONE_MATCH) {
            let header = Header::new(IF_NONE_MATCH, "the `etag` of what you have");
            contract.headers.push(header);
        }
    }

    /// The answer, or only that it is one of them.
    pub(crate) fn or(self, mut response: Response) -> Response {
        let shown = response.headers().get(ETAG).and_then(tags);
        let Some([shown]) = shown.as_deref() else {
            return response;
        };
        let has =
            |line: &HeaderValue| line == "*" || tags(line).is_some_and(|tags| tags.contains(shown));
        if response.status() != StatusCode::OK || !self.0.iter().any(has) {
            return response;
        }
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        *response.body_mut() = Body::empty();
        let headers = response.headers_mut();
        for name in [
            CONTENT_ENCODING,
            CONTENT_LANGUAGE,
            CONTENT_LENGTH,
            CONTENT_RANGE,
            CONTENT_TYPE,
        ] {
            headers.remove(name);
        }
        response
    }
}

/// What the client has seen of the thing it wants to change, from the header `if-match`: the
/// [`ETag`] that came with it. If somebody has changed it since, the answer is a 412, and
/// nobody's change is lost without a word. Who says nothing gets a 428.
///
/// Compare and change in one step. Between a look and a change that follows it, somebody else
/// can be faster:
///
/// ```
/// use ranvier_http::{ETag, IfMatch, NoContent, Path, Problem};
///
/// # async fn update(_: &str, _: (u32, i64)) -> u64 { 0 }
/// async fn close(Path(id): Path<u32>, seen: IfMatch) -> Result<(ETag, NoContent), Problem> {
///     let version: i64 = seen.version()?;
///     let sql = "UPDATE orders SET closed = true, version = version + 1
///                WHERE id = $1 AND version = $2";
///     match update(sql, (id, version)).await {
///         0 => Err(IfMatch::changed()),
///         _ => Ok((ETag::of(version + 1), NoContent)),
///     }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfMatch {
    /// Nothing for `*`: whatever it is, if there is something.
    tags: Option<Vec<String>>,
}

impl IfMatch {
    /// The one [version](ETag::of) that the client has seen, for the condition of a change.
    ///
    /// # Errors
    ///
    /// If it is none that there has ever been, that is a 412. If the client says `*` or several,
    /// it is a 400.
    pub fn version<T: FromStr>(&self) -> Result<T, Problem> {
        let Some([tag]) = self.tags.as_deref() else {
            return Err(Problem::new(400, NO_TAG));
        };
        let version = percent_decode_str(tag).decode_utf8_lossy();
        version.parse().map_err(|_| Self::changed())
    }

    /// Whether the client has seen this state, or does not care which one it is. The thing must
    /// not change before it is changed: hold its lock, or its row with `FOR UPDATE`.
    ///
    /// # Errors
    ///
    /// If it is another one, [a 412](Self::changed).
    pub fn is(&self, now: &ETag) -> Result<(), Problem> {
        let is_seen = |tags: &Vec<String>| tags.contains(&now.0);
        let is_seen = self.tags.as_ref().is_none_or(is_seen);
        is_seen.then_some(()).ok_or_else(Self::changed)
    }

    /// The answer that it is not any more as the client has seen it: a 412.
    pub fn changed() -> Problem {
        Problem::new(412, CHANGED)
    }
}

impl<S: Send + Sync> FromRequest<S> for IfMatch {
    fn describe(contract: &mut Contract) {
        let header = Header::new(IF_MATCH, "the `etag` of what you have seen");
        contract.headers.push(header.required());
        contract.refuses(400, NO_TAG);
        contract.refuses(412, CHANGED);
        contract.refuses(428, NOT_SAID);
    }

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        read(request.headers()).map_err(Reply::into_response)
    }
}

fn read(headers: &HeaderMap) -> Result<IfMatch, Problem> {
    let mut all = Vec::new();
    for line in headers.get_all(IF_MATCH) {
        if line == "*" {
            return Ok(IfMatch { tags: None });
        }
        let tags = tags(line).ok_or_else(|| Problem::new(400, NO_TAG))?;
        all.extend(tags.into_iter().map(str::to_owned));
    }
    if all.is_empty() {
        return Err(Problem::new(428, NOT_SAID));
    }
    Ok(IfMatch { tags: Some(all) })
}
