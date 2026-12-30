//! Who uses it: names and passwords from a file, and a session in a cookie.

use crate::Studio;
use crate::settings::Operator;
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use ranvier_http::http::{HeaderMap, HeaderValue, header};
use ranvier_http::{
    ClientIp, Contract, Extension, FromRequest, Json, NoContent, Problem, Reply, Request, Response,
    SecurityScheme, State,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time::Instant;
use tower_sessions::Session;
use tower_sessions::cookie::time::OffsetDateTime;

/// How long a session lasts without its owner, and at the longest.
pub(crate) const IDLE: Duration = Duration::from_secs(30 * 60);
const LONGEST: Duration = Duration::from_secs(12 * 3600);

/// How often a session is written while somebody works with it.
const TOUCH: Duration = Duration::from_secs(60);

/// So long are wrong passwords remembered, and so many can there be from one address, and
/// for one name from everywhere. The second is large, so that it takes somebody with many
/// addresses to keep an operator out.
const REMEMBERED: Duration = Duration::from_secs(10 * 60);
const FROM_ONE: usize = 10;
const FOR_ONE: usize = 200;

/// Each takes a processor and 19 MiB for a while.
const AT_ONCE: usize = 2;

/// Longer ones are no names and no passwords.
const LONGEST_TEXT: usize = 1024;
const SHORTEST_PASSWORD: usize = 12;

/// The page asks again by itself with this header. That does not keep a session alive.
const BY_ITSELF: &str = "studio-by-itself";

const WHO: &str = "who";
const SINCE: &str = "since";
const SEEN: &str = "seen";

pub(crate) type Answer<T> = Result<T, Problem>;

pub(crate) struct Login {
    operators: Vec<Arc<Operator>>,
    tries: Mutex<HashMap<Tried, Vec<Instant>>>,
    checks: Arc<Semaphore>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Tried {
    From(IpAddr),
    For(String),
}

/// A wrong name and a wrong password are the same for whoever tries.
fn wrong() -> Problem {
    Problem::new(401, "the name or the password is wrong")
}

fn nobody() -> Problem {
    Problem::new(401, "log in first")
}

fn broken(error: impl std::fmt::Display) -> Problem {
    tracing::error!(%error, "the login does not work");
    Problem::new(500, "the login does not work; the log says why")
}

impl Login {
    pub(crate) fn new(operators: Vec<Operator>) -> Self {
        Self {
            operators: operators.into_iter().map(Arc::new).collect(),
            tries: Mutex::default(),
            checks: Arc::new(Semaphore::new(AT_ONCE)),
        }
    }

    /// Nobody can have a password.
    pub(crate) fn is_empty(&self) -> bool {
        self.operators.is_empty()
    }

    pub(crate) fn of(&self, name: &str) -> Option<&Arc<Operator>> {
        self.operators.iter().find(|it| it.name == name)
    }

    /// Counts it before it is known whether it is right, so that many at once are not free.
    /// If there were too many, it is how long to wait.
    pub(crate) fn count(&self, now: Instant, tried: &[Tried; 2]) -> Result<(), Duration> {
        let mut all = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, times| {
            times.retain(|time| now - *time < REMEMBERED);
            !times.is_empty()
        });
        for (tried, limit) in tried.iter().zip([FROM_ONE, FOR_ONE]) {
            if let Some(times) = all.get(tried).filter(|times| times.len() >= limit) {
                return Err(REMEMBERED.saturating_sub(now - times[0]));
            }
        }
        for tried in tried {
            all.entry(tried.clone()).or_default().push(now);
        }
        Ok(())
    }

    /// It was right.
    fn forget(&self, tried: &[Tried; 2]) {
        let mut all = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        for tried in tried {
            if let Some(times) = all.get_mut(tried) {
                times.pop();
            }
        }
    }

    async fn check(&self, name: &str, password: String) -> Answer<Option<Arc<Operator>>> {
        let known = self.of(name).cloned();
        // For a name that nobody has it takes as long.
        let against = known.as_ref().or(self.operators.first()).cloned();
        let permit = self.checks.clone().acquire_owned().await;
        let is_right = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            against.is_some_and(|it| fits(&password, &it.password))
        });
        let is_right = is_right.await.map_err(broken)?;
        Ok(known.filter(|_| is_right))
    }
}

fn fits(password: &str, hash: &str) -> bool {
    let hash = PasswordHash::new(hash);
    hash.is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// What the file has for a password.
pub(crate) fn hash(password: &str) -> Result<String, String> {
    if password.chars().count() < SHORTEST_PASSWORD || password.len() > LONGEST_TEXT {
        return Err(format!(
            "a password has {SHORTEST_PASSWORD} characters or more"
        ));
    }
    let hash = Argon2::default().hash_password(password.as_bytes());
    hash.map(|hash| hash.to_string())
        .map_err(|error| error.to_string())
}

/// One household or office has all addresses of an IPv6 network.
pub(crate) fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(ip) => IpAddr::V6((ip.to_bits() >> 64 << 64).into()),
        ip => ip,
    }
}

/// Somebody who has logged in. What they may do is decided by each service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[schemars(rename = "Operator")]
pub(crate) struct Who {
    pub(crate) name: String,
    pub(crate) roles: Vec<String>,
    /// The only tenant whose executions they see. Nothing: all of them.
    pub(crate) tenant: Option<String>,
}

impl Who {
    /// The headers that say to an Inspector whom Studio acts for.
    pub(crate) fn headers(&self) -> [(&'static str, String); 3] {
        let encoded = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
        let roles: Vec<_> = self.roles.iter().map(|role| encoded(role)).collect();
        let tenant = self.tenant.as_deref().map_or("*".to_owned(), encoded);
        [
            ("ranvier-for", encoded(&self.name)),
            ("ranvier-for-tenant", tenant),
            ("ranvier-for-roles", roles.join(",")),
        ]
    }

    /// Begins their session.
    pub(crate) async fn enter(&self, session: &Session) -> Answer<()> {
        // Whoever knew the cookie from before does not know the new one. `flush` would keep it.
        let begun = async {
            session.clear().await;
            session.cycle_id().await?;
            let now = OffsetDateTime::now_utc().unix_timestamp();
            session.insert(WHO, self).await?;
            session.insert(SINCE, now).await?;
            session.insert(SEEN, now).await
        };
        begun.await.map_err(broken)
    }
}

/// Whoever is logged in.
#[derive(Clone)]
pub(crate) struct Person(pub(crate) Arc<Who>);

impl FromRequest<Studio> for Person {
    fn describe(contract: &mut Contract) {
        contract.needs([SecurityScheme::cookie(crate::COOKIE)]);
    }

    fn keep(&self) -> Option<Self> {
        Some(self.clone())
    }

    async fn from_request(request: &mut Request, studio: &Arc<Studio>) -> Result<Self, Response> {
        let is_by_itself = request.headers().contains_key(BY_ITSELF);
        let Extension(session): Extension<Session> = Extension::take(request, studio).await?;
        let person = person(&session, is_by_itself).await;
        person.map_err(Reply::into_response)
    }
}

pub(crate) async fn person(session: &Session, is_by_itself: bool) -> Answer<Person> {
    let who: Option<Who> = session.get(WHO).await.map_err(broken)?;
    let Some(who) = who else {
        return Err(nobody());
    };
    let since: Option<i64> = session.get(SINCE).await.map_err(broken)?;
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let is_over = |since: i64| now - since >= LONGEST.as_secs().cast_signed();
    if since.is_none_or(is_over) {
        session.flush().await.map_err(broken)?;
        return Err(nobody());
    }
    let seen: Option<i64> = session.get(SEEN).await.map_err(broken)?;
    let is_old = now - seen.unwrap_or_default() >= TOUCH.as_secs().cast_signed();
    if is_old && !is_by_itself {
        // What is written lives on for as long as a new one.
        session.insert(SEEN, now).await.map_err(broken)?;
    }
    Ok(Person(Arc::new(who)))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Password {
    name: String,
    password: String,
}

impl From<&Operator> for Who {
    fn from(it: &Operator) -> Self {
        Self {
            name: it.name.clone(),
            roles: it.roles.clone(),
            tenant: it.tenant.clone(),
        }
    }
}

/// An answer that says when to try again.
pub(crate) struct Later(Duration);

impl From<Later> for Response {
    fn from(Later(wait): Later) -> Self {
        let why = "there were too many wrong passwords; try again later";
        let seconds = wait.as_secs() + 1;
        let headers = HeaderMap::from_iter([(header::RETRY_AFTER, HeaderValue::from(seconds))]);
        (headers, Problem::new(429, why)).into_response()
    }
}

pub(crate) async fn log_in(
    State(studio): State<Studio>,
    ClientIp(ip): ClientIp,
    Extension(session): Extension<Session>,
    Json(Password { name, password }): Json<Password>,
) -> Result<Json<Who>, Response> {
    let refused = |problem: Problem| problem.into_response();
    if name.len().max(password.len()) > LONGEST_TEXT {
        return Err(refused(wrong()));
    }
    let login = &studio.login;
    let tried = [Tried::From(network(ip)), Tried::For(name.clone())];
    if let Err(wait) = login.count(Instant::now(), &tried) {
        tracing::warn!(%ip, "too many wrong passwords");
        return Err(Later(wait).into());
    }
    let found = login.check(&name, password).await.map_err(refused)?;
    let Some(operator) = found else {
        // The name may be a password that somebody has written into the wrong field.
        let name = login.of(&name).map(|it| it.name.as_str());
        tracing::warn!(%ip, name, "a wrong password");
        return Err(refused(wrong()));
    };
    login.forget(&tried);
    let who = Who::from(&*operator);
    who.enter(&session).await.map_err(refused)?;
    tracing::info!(%ip, name = who.name, "logged in");
    Ok(Json(who))
}

pub(crate) async fn who(Person(who): Person) -> Json<Who> {
    Json(who.as_ref().clone())
}

pub(crate) async fn log_out(Extension(session): Extension<Session>) -> Answer<NoContent> {
    session.flush().await.map_err(broken)?;
    Ok(NoContent)
}
