use crate::contract::{Answer, Content, Contract, Header};
use crate::{Anybody, ClientIp, FromRequest, Next, Policy, Problem, Reply, Request, Response};
use http::HeaderValue;
use http::header::RETRY_AFTER;
use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasher, Hash, RandomState};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::time::Instant;

const TOO_MANY: &str = "there are too many requests";

/// How many there can be that have not all of their requests again.
const MOST: usize = 1 << 18;

/// How many requests somebody can make. The next one is a 429 that says in `retry-after` when it is
/// worth trying again.
///
/// With 100 for a minute, somebody who comes for the first time can make 100 at once. They come
/// back evenly, here one every 0.6 seconds, until there are 100 again. What was refused does not
/// count. All routes that have the same policy count together.
///
/// Each process counts for itself, and begins anew when it starts. With three of them, somebody can
/// make up to three times as many. That is enough against programs that run wild and against
/// guessing passwords. It is not for what is paid for.
///
/// ```
/// use ranvier_http::{NoContent, RateLimit, Routes};
/// # use ranvier_http::{Contract, FromRequest, Request, Response};
/// # use std::sync::Arc;
/// use std::time::Duration;
/// # #[derive(Clone)]
/// # struct User { id: u64 }
/// # impl FromRequest<()> for User {
/// #     fn describe(_: &mut Contract) {}
/// #     async fn from_request(_: &mut Request, _: &Arc<()>) -> Result<Self, Response> {
/// #         Ok(Self { id: 1 })
/// #     }
/// # }
/// # async fn search() -> NoContent { NoContent }
/// # async fn sign_in() -> NoContent { NoContent }
///
/// const MINUTE: Duration = Duration::from_secs(60);
///
/// let searches = Routes::new()
///     .get("/search", search)
///     .policy(RateLimit::by(|user: &User| user.id, 100, MINUTE));
/// let routes: Routes<()> = Routes::new()
///     .post("/sign-in", sign_in)
///     .policy(RateLimit::by_address(10, MINUTE))
///     .nest("/", searches);
/// ```
pub struct RateLimit<K> {
    whose: Arc<dyn Fn(&K) -> u64 + Send + Sync>,
    /// How long it takes until one request comes back.
    each: Duration,
    /// How long it takes until all of them have.
    all: Duration,
    /// When everybody will have all of theirs again, by the hash of who it is.
    until: Mutex<HashMap<u64, Instant>>,
}

impl RateLimit<ClientIp> {
    /// So many for every [address](ClientIp), if nobody knows yet who asks. Of an IPv6 address
    /// the first half counts: whoever has one has all with the same.
    ///
    /// Behind a proxy that the server does not [trust](crate::Server::trust_proxies), all
    /// clients have the address of the proxy.
    ///
    /// # Panics
    ///
    /// As [`by`](Self::by).
    pub fn by_address(count: u32, time: Duration) -> Self {
        let whose = |ip: &ClientIp| match ip.0 {
            IpAddr::V4(address) => u64::from(address.to_bits()),
            // Different from those of IPv4, which have only zeros at their beginning.
            IpAddr::V6(address) => (address.to_bits() >> 64) as u64,
        };
        Self::by(whose, count, time)
    }
}

impl RateLimit<Anybody> {
    /// So many for everybody together, for what is expensive whoever wants it.
    ///
    /// # Panics
    ///
    /// As [`by`](Self::by).
    pub fn of_all(count: u32, time: Duration) -> Self {
        Self::by(|_| (), count, time)
    }
}

impl<K> RateLimit<K> {
    /// So many for each: `whose` says whose a request is, such as the id of the user.
    ///
    /// # Panics
    ///
    /// If it is none at all, or in no time.
    pub fn by<H: Hash>(
        whose: impl Fn(&K) -> H + Send + Sync + 'static,
        count: u32,
        time: Duration,
    ) -> Self {
        let each = time.checked_div(count).unwrap_or_default();
        assert!(!each.is_zero(), "{count} requests in {time:?} are no limit");
        // With a secret of its own: nobody can look for two that are the same.
        let hasher = RandomState::new();
        Self {
            whose: Arc::new(move |key| hasher.hash_one(whose(key))),
            each,
            all: time,
            until: Mutex::default(),
        }
    }

    /// Nothing if there is one left, which is taken. Otherwise how long it takes until there is.
    pub(crate) fn take(&self, whose: u64, now: Instant) -> Option<Duration> {
        let mut until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        let full = until.get(&whose).copied().filter(|until| *until > now);
        let next = full.unwrap_or(now) + self.each;
        let wait = next.saturating_duration_since(now + self.all);
        if !wait.is_zero() {
            return Some(wait);
        }
        if until.len() >= MOST && !until.contains_key(&whose) {
            forget(&mut until, now);
        }
        until.insert(whose, next);
        None
    }

    #[cfg(test)]
    pub(crate) fn known(&self) -> usize {
        self.until.lock().unwrap().len()
    }
}

/// Makes room: without all who have their requests again anyway, and if those are few, without the
/// half that is next.
fn forget(until: &mut HashMap<u64, Instant>, now: Instant) {
    until.retain(|_, until| *until > now);
    if until.len() > MOST / 2 {
        let mut times: Vec<_> = until.values().copied().collect();
        let (_, middle, _) = times.select_nth_unstable(MOST / 2);
        let middle = *middle;
        until.retain(|_, until| *until > middle);
    }
}

impl<K> fmt::Debug for RateLimit<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RateLimit")
            .field("each", &self.each)
            .field("all", &self.all)
            .finish_non_exhaustive()
    }
}

impl<S: Send + Sync + 'static, K: FromRequest<S>> Policy<S> for RateLimit<K> {
    fn describe(&self, contract: &mut Contract) {
        K::describe(contract);
        let wait = Header::new(RETRY_AFTER, "the seconds until there is one again");
        let refusal = Answer::new(429, TOO_MANY).content(Content::problem());
        contract.answers(refusal.header(wait.required()));
    }

    async fn around(&self, mut request: Request, state: &Arc<S>, next: Next) -> Response {
        let whose = match K::take(&mut request, state).await {
            Ok(key) => (self.whose)(&key),
            Err(response) => return response,
        };
        let Some(wait) = self.take(whose, Instant::now()) else {
            return next.run(request).await;
        };
        let mut refusal = Problem::new(429, TOO_MANY).into_response();
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
        let headers = refusal.headers_mut();
        headers.insert(RETRY_AFTER, HeaderValue::from(seconds));
        refusal
    }
}
