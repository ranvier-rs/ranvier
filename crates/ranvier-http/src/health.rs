use crate::{Response, Route, Routes, Untyped, reply::Reply};
use http::header::CACHE_CONTROL;
use http::{HeaderValue, StatusCode};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::Instant;

/// How long a check may take. Whoever asks does not wait much longer either.
const LONGEST: Duration = Duration::from_secs(2);
/// How long an answer is given again, so that nobody can keep the database busy with it.
const FRESH: Duration = Duration::from_secs(1);

/// Something without which the application cannot answer requests, such as its database.
///
/// An async closure is one too.
pub trait Check: Send + Sync + 'static {
    /// Looks whether it is there. An error is written to the log, and whoever asks sees only
    /// the name of the check.
    fn ready(&self) -> impl Future<Output = Result<(), CheckError>> + Send;
}

/// Why a [`Check`] fails. Any error becomes one with `?`, and any text with `into()`.
pub type CheckError = Box<dyn std::error::Error + Send + Sync>;

impl<F, R> Check for F
where
    F: Fn() -> R + Send + Sync + 'static,
    R: Future<Output = Result<(), CheckError>> + Send,
{
    fn ready(&self) -> impl Future<Output = Result<(), CheckError>> + Send {
        self()
    }
}

type Checking<'a> = Pin<Box<dyn Future<Output = Result<(), CheckError>> + Send + 'a>>;

trait AnyCheck: Send + Sync {
    fn ready(&self) -> Checking<'_>;
}

impl<C: Check> AnyCheck for C {
    fn ready(&self) -> Checking<'_> {
        Box::pin(Check::ready(self))
    }
}

/// Tells whatever is in front of the application whether to send requests to it.
///
/// `GET /livez` is always a 200: the process answers. If it does not, start it anew. `GET
/// /readyz` is a 200 if every check is fine, and a 503 if not, or if the server is about to
/// [stop](crate::Server::health): send the requests to another one.
///
/// ```
/// use ranvier_http::{Health, Routes};
///
/// # async fn ping() -> std::io::Result<()> { Ok(()) }
/// let health = Health::new().check("mail", async || Ok(ping().await?));
/// let routes: Routes<()> = Routes::new().nest("/", health.routes());
/// ```
#[derive(Clone, Default)]
pub struct Health {
    checks: Vec<(String, Arc<dyn AnyCheck>)>,
    leaves: Arc<AtomicBool>,
}

#[derive(Serialize)]
struct Ready {
    ready: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stopping: bool,
    checks: BTreeMap<String, bool>,
}

impl Health {
    /// Without a check it is ready until it stops.
    pub fn new() -> Self {
        Self::default()
    }

    /// Nothing can be answered without this. If other parts of the application can do
    /// without it, do not check it: otherwise they are taken away too.
    ///
    /// # Panics
    ///
    /// If there is another one with this name.
    #[must_use]
    pub fn check(mut self, name: impl Into<String>, check: impl Check) -> Self {
        let name = name.into();
        let is_new = self.checks.iter().all(|(known, _)| *known != name);
        assert!(is_new, "two checks are named {name:?}");
        self.checks.push((name, Arc::new(check)));
        self
    }

    /// From now on it is not ready any more. A [`Server`](crate::Server) does this itself
    /// when it is told to stop.
    pub fn leave(&self) {
        self.leaves.store(true, Ordering::SeqCst);
    }

    /// `/livez` and `/readyz`. They are for the machine in front and not in the document
    /// for clients. Whoever can ask sees the names of the checks and whether they are fine.
    pub fn routes<S: Send + Sync + 'static>(&self) -> Routes<S> {
        let last = Arc::new(Mutex::new(None));
        let health = self.clone();
        let ready = move || {
            let (health, last) = (health.clone(), last.clone());
            async move { health.answer(&last).await }
        };
        let live = async || uncached(Untyped(serde_json::json!({ "live": true })));
        Routes::new()
            .get(Route::new("/livez").internal(), live)
            .get(Route::new("/readyz").internal(), ready)
    }

    async fn answer(&self, last: &Mutex<Option<(Instant, BTreeMap<String, bool>)>>) -> Response {
        let stops = || self.leaves.load(Ordering::SeqCst);
        let mut checks = BTreeMap::new();
        if !stops() {
            // Whoever comes meanwhile waits for the same answer.
            let mut last = last.lock().await;
            checks = match &*last {
                Some((since, checks)) if since.elapsed() < FRESH => checks.clone(),
                before => {
                    let before = before.as_ref().map(|(_, checks)| checks);
                    let checks = self.look(before).await;
                    *last = Some((Instant::now(), checks.clone()));
                    checks
                }
            };
        }
        // It may have been told meanwhile.
        let stopping = stops();
        let ready = !stopping && checks.values().all(|is_fine| *is_fine);
        let mut response = uncached(Untyped(Ready {
            ready,
            stopping,
            checks,
        }));
        if !ready {
            *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        }
        response
    }

    /// All of them at the same time.
    async fn look(&self, before: Option<&BTreeMap<String, bool>>) -> BTreeMap<String, bool> {
        let mut found: BTreeMap<_, _> = self
            .checks
            .iter()
            .map(|(name, _)| (name.clone(), false))
            .collect();
        let mut looks = JoinSet::new();
        for (name, check) in self.checks.iter().cloned() {
            looks.spawn(async move {
                let found = tokio::time::timeout(LONGEST, check.ready()).await;
                (
                    name,
                    found.unwrap_or_else(|_| Err("it took too long".into())),
                )
            });
        }
        // One that panics is not fine either, and its message is in the log already.
        while let Some(looked) = looks.join_next().await {
            let Ok((name, result)) = looked else {
                continue;
            };
            if let Err(error) = &result
                && before.is_none_or(|before| before.get(&name) != Some(&false))
            {
                tracing::warn!(check = name, %error, "not ready");
            }
            found.insert(name, result.is_ok());
        }
        found
    }
}

fn uncached(reply: impl Reply) -> Response {
    let mut response = reply.into_response();
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

impl fmt::Debug for Health {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self.checks.iter().map(|(name, _)| name);
        f.debug_set().entries(names).finish()
    }
}
