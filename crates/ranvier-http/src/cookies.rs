use crate::contract::{Contract, Header};
use crate::{FromRequest, Problem, Reply, Request, Response};
use http::HeaderValue;
use http::header::{COOKIE, SET_COOKIE};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// The cookies of a request, as an argument of a handler.
///
/// A name that is there twice has its first value: that is the one whose path is
/// closest to the one that is asked for.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Cookies(BTreeMap<String, String>);

impl Cookies {
    /// The value of the cookie with this name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// Those of a request, for a [`FromRequest`] of your own.
    pub fn of(request: &Request) -> Self {
        let mut cookies = BTreeMap::new();
        for line in request.headers().get_all(COOKIE) {
            let Ok(line) = line.to_str() else {
                continue;
            };
            // One that cannot be read does not hide the others.
            for cookie in cookie::Cookie::split_parse_encoded(line).flatten() {
                let name = cookie.name().to_owned();
                cookies.entry(name).or_insert(cookie.value().to_owned());
            }
        }
        Self(cookies)
    }
}

/// Only the names: a value may be all that somebody needs to be another person.
impl fmt::Debug for Cookies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl<S: Send + Sync> FromRequest<S> for Cookies {
    fn describe(_: &mut Contract) {}

    async fn from_request(request: &mut Request, _: &Arc<S>) -> Result<Self, Response> {
        Ok(Self::of(request))
    }
}

/// A cookie for the browser. Return it with the answer: `(cookie, NoContent)`, and two
/// of them as `(cookie, (another, NoContent))`.
///
/// If nothing else is said, scripts cannot read it, it is sent over HTTPS only, and to
/// all paths of this host, and not with what other sites make the browser send (`lax`). It
/// is gone when the browser is closed. A name that starts with `__Host-` lets browsers
/// make sure that no other host has set it.
///
/// ```
/// use ranvier_http::{Cookie, NoContent, Reply};
/// use std::time::Duration;
///
/// let day = Duration::from_secs(24 * 60 * 60);
/// let cookie = Cookie::new("__Host-session", "a long random text").max_age(day);
/// let answer = (cookie, NoContent).into_response();
/// assert_eq!(
///     answer.headers()["set-cookie"],
///     "__Host-session=a%20long%20random%20text; HttpOnly; SameSite=Lax; Secure; Path=/; \
///      Max-Age=86400"
/// );
/// ```
#[derive(Clone)]
pub struct Cookie(cookie::Cookie<'static>);

impl Cookie {
    /// A cookie with this name and value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        let cookie = cookie::Cookie::build((name.into(), value.into()))
            .http_only(true)
            .secure(true)
            .same_site(cookie::SameSite::Lax)
            .path("/");
        Self(cookie.build())
    }

    /// Takes the cookie with this name away from the browser.
    pub fn gone(name: impl Into<String>) -> Self {
        Self::new(name, "").max_age(Duration::ZERO)
    }

    /// The browser keeps it for this long, also if it is closed.
    #[must_use]
    pub fn max_age(mut self, age: Duration) -> Self {
        let seconds = i64::try_from(age.as_secs()).unwrap_or(i64::MAX);
        self.0.set_max_age(cookie::time::Duration::seconds(seconds));
        self
    }

    /// It is not even sent if somebody comes by a link of another site. They look as if
    /// they were not signed in then.
    #[must_use]
    pub fn strict(mut self) -> Self {
        self.0.set_same_site(cookie::SameSite::Strict);
        self
    }

    /// Scripts of the page can read it.
    #[must_use]
    pub fn for_scripts(mut self) -> Self {
        self.0.set_http_only(false);
        self
    }

    /// It is also sent without HTTPS. Browsers do so for `localhost` anyway, so this
    /// is only for tests on another machine.
    #[must_use]
    pub fn without_https(mut self) -> Self {
        self.0.set_secure(false);
        self
    }
}

/// Without the value.
impl fmt::Debug for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Cookie").field(&self.0.name()).finish()
    }
}

impl<R: Reply> Reply for (Cookie, R) {
    fn describe(contract: &mut Contract) {
        let mut own = Contract::default();
        R::describe(&mut own);
        for answer in own.answers {
            contract.answers(answer.header(Header::new(SET_COOKIE, "a cookie")));
        }
    }

    fn into_response(self) -> Response {
        let (Cookie(cookie), reply) = self;
        let mut response = reply.into_response();
        match HeaderValue::from_str(&cookie.encoded().to_string()) {
            Ok(cookie) => {
                response.headers_mut().append(SET_COOKIE, cookie);
                response
            }
            Err(_) => {
                tracing::error!("a cookie cannot be written as a header");
                Problem::new(500, "the response could not be written").into_response()
            }
        }
    }
}
