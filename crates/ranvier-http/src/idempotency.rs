use crate::contract::{Contract, Header};
use crate::extract::limit;
use crate::health::CheckError;
use crate::{Body, FromRequest, Next, Policy, Problem, Reply, Request, Response};
use http::header::{HeaderName, SET_COOKIE};
use http::{HeaderValue, Method};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::time::Instant;
use tracing::Instrument;

const KEY: HeaderName = HeaderName::from_static("idempotency-key");
const REPLAYED: HeaderName = HeaderName::from_static("idempotency-replayed");
/// The largest answer that is kept.
const LARGEST: u64 = 1 << 20;
/// How much [`IdempotencyMemory`] keeps.
const MEMORY: usize = 64 << 20;
/// How long an answer may take to be kept, after the longest time of a request.
const LAST_WRITE: Duration = Duration::from_secs(10);

const UNDER_WAY: &str = "the first request with this key is still under way";
const OTHER: &str = "another request had this key";
const WRONG_KEY: &str = "`idempotency-key` has 1 to 255 visible characters";
const NO_KEY: &str = "the request needs an `idempotency-key`";
const LOST: &str = "it was done, and its answer is too large to be given again";

/// Does a request once that comes twice, because the client did not get the answer and has
/// asked again.
///
/// The client makes up a key for each thing it wants, such as a UUID, and sends it as the header
/// `idempotency-key` each time it asks for that thing. The first request is done, also if the
/// client goes away meanwhile. The next ones get the same answer, with the header
/// `idempotency-replayed`, or a 409 as long as there is none. If one of them asks for something
/// else, it is a 422.
///
/// An answer of 400 or more is not kept, since nothing should have been done then: the next
/// request is done anew. So is one that comes after the process has died in between, or after
/// the first has taken too long, although that may have been done. What must not happen twice
/// even then belongs into a workflow, which is started with the key in its id.
///
/// `GET`, `HEAD` and `OPTIONS` are not affected.
///
/// ```
/// use ranvier_http::{Idempotency, IdempotencyMemory, NoContent, Routes};
/// # use ranvier_http::{Contract, FromRequest, Request, Response};
/// # use std::sync::Arc;
/// # struct User { name: String }
/// # impl FromRequest<()> for User {
/// #     fn describe(_: &mut Contract) {}
/// #     async fn from_request(_: &mut Request, _: &Arc<()>) -> Result<Self, Response> {
/// #         Ok(Self { name: "ann".to_owned() })
/// #     }
/// # }
/// # async fn comment() -> NoContent { NoContent }
///
/// let once = Idempotency::by(|user: &User| user.name.clone(), IdempotencyMemory::new());
/// let routes: Routes<()> = Routes::new().post("/comments", comment).policy(once);
/// ```
pub struct Idempotency<K, M> {
    store: Arc<M>,
    whose: Arc<dyn Fn(&K) -> String + Send + Sync>,
    is_required: bool,
    longest: Duration,
    keep: Duration,
}

/// Everybody who asks, whoever it is.
#[derive(Clone, Copy, Debug)]
pub struct Anybody;

impl<S: Send + Sync> FromRequest<S> for Anybody {
    fn describe(_: &mut Contract) {}

    async fn from_request(_: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        Ok(Self)
    }
}

impl<M: IdempotencyStore> Idempotency<Anybody, M> {
    /// For requests of which nobody knows whose they are. Whoever knows the key of
    /// somebody else, and what they have asked for, gets their answer.
    pub fn of_anybody(store: M) -> Self {
        Self::by(|_| String::new(), store)
    }
}

impl<K, M: IdempotencyStore> Idempotency<K, M> {
    /// `whose` says whose a request is, such as the id of the user. Two of them can have the
    /// same key, and never get each other's answer.
    pub fn by(whose: impl Fn(&K) -> String + Send + Sync + 'static, store: M) -> Self {
        Self {
            store: Arc::new(store),
            whose: Arc::new(whose),
            is_required: false,
            longest: Duration::from_secs(60),
            keep: Duration::from_secs(24 * 60 * 60),
        }
    }

    /// A request without a key is a 400.
    #[must_use]
    pub fn required(self) -> Self {
        Self {
            is_required: true,
            ..self
        }
    }

    /// How long a request may take, a minute if not set. Then it is dropped, the answer is a 503,
    /// and the next one with its key is done. If the process dies, the key is free a little
    /// after this time.
    #[must_use]
    pub fn longest(self, limit: Duration) -> Self {
        Self {
            longest: limit,
            ..self
        }
    }

    /// How long an answer is given again, a day if not set.
    #[must_use]
    pub fn keep(self, time: Duration) -> Self {
        Self { keep: time, ..self }
    }
}

impl<K, M> fmt::Debug for Idempotency<K, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Idempotency")
            .field("longest", &self.longest)
            .field("keep", &self.keep)
            .finish_non_exhaustive()
    }
}

/// A request with a key, for an [`IdempotencyStore`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Claim {
    /// Whose key it is, for what and which, as a hash of 64 letters. There is one entry for each.
    pub place: String,
    /// What is asked for, as a hash of 64 letters.
    pub fingerprint: String,
    /// This request, which is another one each time: a UUID.
    pub owner: String,
}

impl Claim {
    /// One for a test of a store. [`Idempotency`] makes its own.
    pub fn new(
        place: impl Into<String>,
        fingerprint: impl Into<String>,
        owner: impl Into<String>,
    ) -> Self {
        Self {
            place: place.into(),
            fingerprint: fingerprint.into(),
            owner: owner.into(),
        }
    }
}

/// What an [`IdempotencyStore`] knows of a place.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Claimed {
    /// It was free, and is taken now.
    New,
    /// Somebody else has it, with this fingerprint.
    Taken {
        /// What they have asked for.
        fingerprint: String,
        /// Their answer, if there is one yet.
        answer: Option<Vec<u8>>,
    },
}

/// Where the answers are kept: a table that all processes of an application share, for
/// example. [`IdempotencyMemory`] is for one process.
pub trait IdempotencyStore: Send + Sync + 'static {
    /// Takes the place for `longest`, if there is no entry or it is over. Of two that come at the
    /// same time, one gets it.
    fn begin(
        &self,
        claim: &Claim,
        longest: Duration,
    ) -> impl Future<Output = Result<Claimed, CheckError>> + Send;

    /// Keeps the answer for this time from now. Without one it frees the place. If the place
    /// does not belong to the `owner` of the claim any more, nothing happens.
    fn finish(
        &self,
        claim: &Claim,
        answer: Option<(&[u8], Duration)>,
    ) -> impl Future<Output = Result<(), CheckError>> + Send;
}

impl<S, K, M> Policy<S> for Idempotency<K, M>
where
    S: Send + Sync + 'static,
    K: FromRequest<S>,
    M: IdempotencyStore,
{
    fn describe(&self, contract: &mut Contract) {
        if contract.method.as_ref().is_some_and(only_reads) {
            return;
        }
        K::describe(contract);
        let what = "a text of your own for what you ask for, and the same if you ask again";
        let mut header = Header::new(KEY, what);
        header.required = self.is_required;
        contract.headers.push(header);
        contract.refuses(400, if self.is_required { NO_KEY } else { WRONG_KEY });
        contract.refuses(409, UNDER_WAY);
        contract.refuses(422, OTHER);
        contract.refuses(503, "it took too long");
    }

    async fn around(&self, mut request: Request, state: &Arc<S>, next: Next) -> Response {
        if only_reads(request.method()) || next.contract().is_none() {
            return next.run(request).await;
        }
        let key = match request.headers().get(KEY) {
            Some(key) => key.to_str().unwrap_or_default().to_owned(),
            None if self.is_required => return refuse(400, NO_KEY),
            None => return next.run(request).await,
        };
        if key.is_empty() || key.len() > 255 {
            return refuse(400, WRONG_KEY);
        }
        let whose = match K::take(&mut request, state).await {
            Ok(user) => (self.whose)(&user),
            Err(response) => return response,
        };
        let limit = limit(&request);
        let body = match request.body_mut().read(limit).await {
            Ok(body) => body,
            Err(error) => return error.into_response(),
        };
        let uri = request.uri();
        let method = request.method().as_str();
        let claim = Claim::new(
            hash([&whose, method, uri.path(), &key].map(str::as_bytes)),
            hash([uri.query().unwrap_or_default().as_bytes(), &body]),
            uuid::Uuid::new_v4().to_string(),
        );
        *request.body_mut() = Body::from(body);
        match self.store.begin(&claim, self.longest + LAST_WRITE).await {
            Ok(Claimed::New) => {}
            Ok(Claimed::Taken { fingerprint, .. }) if fingerprint != claim.fingerprint => {
                return refuse(422, OTHER);
            }
            Ok(Claimed::Taken { answer: None, .. }) => return refuse(409, UNDER_WAY),
            Ok(Claimed::Taken {
                answer: Some(answer),
                ..
            }) => {
                return replay(&answer).unwrap_or_else(|| {
                    tracing::error!("an answer that was kept cannot be read");
                    refuse(500, "something went wrong")
                });
            }
            Err(error) => {
                tracing::error!(%error, "the store for idempotency does not answer");
                return refuse(503, "try again later");
            }
        }
        let (store, longest, keep) = (self.store.clone(), self.longest, self.keep);
        // The request holds a `Stopping`, so the server waits for this.
        let work = async move {
            let answered = tokio::time::timeout(longest, next.run(request)).await;
            let response = answered.unwrap_or_else(|_| refuse(503, "it took too long"));
            let (response, answer) = written(response).await;
            let answer = answer.as_deref().map(|answer| (answer, keep));
            if let Err(error) = store.finish(&claim, answer).await {
                tracing::error!(%error, "an answer was not kept");
            }
            response
        };
        tokio::spawn(work.in_current_span())
            .await
            .unwrap_or_else(|_| refuse(500, "something went wrong"))
    }
}

fn only_reads(method: &Method) -> bool {
    [Method::GET, Method::HEAD, Method::OPTIONS].contains(method)
}

fn refuse(status: u16, why: &str) -> Response {
    Problem::new(status, why).into_response()
}

fn hash<const N: usize>(parts: [&[u8]; N]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        // With their lengths, so that nobody moves a letter from one to the next.
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    let hash = hash.finalize();
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// An answer that is kept: this as a line of JSON, and the body after it.
#[derive(Serialize, Deserialize)]
struct Head {
    status: u16,
    headers: Vec<(String, String)>,
    /// It was too large, or had no end.
    is_lost: bool,
}

/// The response, and what is kept of it.
async fn written(mut response: Response) -> (Response, Option<Vec<u8>>) {
    if response.status().as_u16() >= 400 {
        return (response, None);
    }
    let size = http_body::Body::size_hint(response.body()).exact();
    let is_lost = size.is_none_or(|size| size > LARGEST);
    let mut body = bytes::Bytes::new();
    if !is_lost {
        body = match response.body_mut().read(LARGEST as usize).await {
            Ok(body) => body,
            Err(error) => return (error.into_response(), None),
        };
        *response.body_mut() = Body::from(body.clone());
    }
    // Whoever asks again may be somebody else, and a cookie can make them the first one.
    let headers = response.headers().iter();
    let headers = headers.filter(|(name, _)| *name != SET_COOKIE);
    let headers = headers.filter_map(|(name, value)| {
        let value = value.to_str().ok()?;
        Some((name.to_string(), value.to_owned()))
    });
    let head = Head {
        status: response.status().as_u16(),
        headers: headers.collect(),
        is_lost,
    };
    let mut kept = serde_json::to_vec(&head).unwrap_or_default();
    kept.push(b'\n');
    kept.extend_from_slice(&body);
    (response, Some(kept))
}

fn replay(kept: &[u8]) -> Option<Response> {
    let end = kept.iter().position(|byte| *byte == b'\n')?;
    let head: Head = serde_json::from_slice(&kept[..end]).ok()?;
    if head.is_lost {
        return Some(refuse(409, LOST));
    }
    let mut response = Response::new(Body::from(kept[end + 1..].to_vec()));
    *response.status_mut() = http::StatusCode::from_u16(head.status).ok()?;
    for (name, value) in head.headers {
        let name = HeaderName::try_from(name).ok()?;
        let value = HeaderValue::try_from(value).ok()?;
        response.headers_mut().append(name, value);
    }
    let headers = response.headers_mut();
    headers.insert(REPLAYED, HeaderValue::from_static("true"));
    Some(response)
}

/// Keeps the answers in the memory of the process: for one that is alone, and for tests. They
/// are gone when it ends. If there are more than 64 MiB of them, requests with a new key are
/// a 503 until some are over.
#[derive(Clone, Debug, Default)]
pub struct IdempotencyMemory(Arc<Mutex<Entries>>);

#[derive(Debug, Default)]
struct Entries {
    all: HashMap<String, Entry>,
    /// When there are so many, those that are over are thrown away.
    sweep_at: usize,
    /// The size of all answers, and something for each entry.
    size: usize,
}

#[derive(Debug)]
struct Entry {
    fingerprint: String,
    owner: String,
    until: Instant,
    answer: Option<Vec<u8>>,
}

impl Entry {
    fn size(&self) -> usize {
        500 + self.answer.as_ref().map_or(0, Vec::len)
    }
}

impl Entries {
    fn sweep(&mut self, now: Instant) {
        self.all.retain(|_, entry| entry.until > now);
        self.sweep_at = (self.all.len() * 2).max(1000);
        self.size = self.all.values().map(Entry::size).sum();
    }
}

impl IdempotencyMemory {
    /// With nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries().all.len()
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Entries> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl IdempotencyStore for IdempotencyMemory {
    async fn begin(&self, claim: &Claim, longest: Duration) -> Result<Claimed, CheckError> {
        let mut entries = self.entries();
        let now = Instant::now();
        if entries.all.len() >= entries.sweep_at {
            entries.sweep(now);
        }
        if let Some(entry) = entries.all.get(&claim.place)
            && entry.until > now
        {
            return Ok(Claimed::Taken {
                fingerprint: entry.fingerprint.clone(),
                answer: entry.answer.clone(),
            });
        }
        if entries.size > MEMORY {
            entries.sweep(now);
            if entries.size > MEMORY {
                return Err("there are too many answers in memory".into());
            }
        }
        let entry = Entry {
            fingerprint: claim.fingerprint.clone(),
            owner: claim.owner.clone(),
            until: now + longest,
            answer: None,
        };
        entries.size += entry.size();
        let before = entries.all.insert(claim.place.clone(), entry);
        entries.size -= before.map_or(0, |before| before.size());
        Ok(Claimed::New)
    }

    async fn finish(
        &self,
        claim: &Claim,
        answer: Option<(&[u8], Duration)>,
    ) -> Result<(), CheckError> {
        let mut entries = self.entries();
        let is_own = |entry: &Entry| entry.owner == claim.owner;
        if !entries.all.get(&claim.place).is_some_and(is_own) {
            return Ok(());
        }
        let entry = entries.all.remove(&claim.place);
        let entry = entry.map(|entry| (entry.size(), entry));
        if let Some((size, mut entry)) = entry {
            entries.size -= size;
            if let Some((answer, keep)) = answer {
                entry.answer = Some(answer.to_vec());
                entry.until = Instant::now() + keep;
                entries.size += entry.size();
                entries.all.insert(claim.place.clone(), entry);
            }
        }
        Ok(())
    }
}
