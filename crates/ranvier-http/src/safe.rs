//! What an application should have around all of its routes.

#[cfg(feature = "websocket")]
use crate::policy::Way;
use crate::policy::{Inner, Next, Policy, Rest, call};
use crate::{Contract, Problem, Reply, Request, Response};
use http::header::{
    CONTENT_SECURITY_POLICY, HeaderMap, HeaderName, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};
use http::{HeaderValue, Method};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tower_http::csrf::{Csrf, CsrfLayer, ProtectionError};
use tower_layer::Layer;

/// Refuses what the page of another site makes a browser send: with the cookies of
/// whoever looks at that page, it would be done in their name.
///
/// Every application that knows people by a cookie needs this. Browsers say where a request
/// comes from (`sec-fetch-site`, `origin`); what does not say it is no browser, and has no
/// cookies of anybody else. `GET`, `HEAD` and `OPTIONS` go through: they must not change
/// anything. Only a `WebSocket` asks this too, and then the innermost of these counts.
///
/// ```
/// use ranvier_http::{NoContent, OwnSite, Routes};
///
/// async fn sign_out() -> NoContent { NoContent }
///
/// let routes: Routes<()> = Routes::new()
///     .post("/sign-out", sign_out)
///     .policy(OwnSite::only().and("https://app.example.com"));
/// ```
#[derive(Clone)]
pub struct OwnSite {
    layer: CsrfLayer<Refuse>,
    service: Csrf<Inner, Refuse>,
}

type Refuse = fn(ProtectionError) -> Response;

pub(crate) const ELSEWHERE: &str = "the request comes from another site";

fn refuse(_: ProtectionError) -> Response {
    Problem::new(403, ELSEWHERE).into_response()
}

impl OwnSite {
    /// Only pages of the host that is asked. A subdomain is another one.
    pub fn only() -> Self {
        Self::with(CsrfLayer::new().with_rejection_response(refuse as Refuse))
    }

    /// Pages of this site too, written as browsers do: `https://app.example.com`.
    ///
    /// # Panics
    ///
    /// If it is not written like that.
    #[must_use]
    pub fn and(self, origin: &str) -> Self {
        match self.layer.add_trusted_origin(origin) {
            Ok(layer) => Self::with(layer),
            Err(error) => panic!("{origin:?} is no site: {error}"),
        }
    }

    /// Whether the page that opens a WebSocket is one of them. That begins with a `GET`, which
    /// would go through.
    #[cfg(feature = "websocket")]
    pub(crate) async fn knows(&self, request: &Request) -> bool {
        let mut asked = Request::new(crate::Body::empty());
        *asked.method_mut() = Method::POST;
        *asked.uri_mut() = request.uri().clone();
        *asked.headers_mut() = request.headers().clone();
        let yes = Way {
            links: Vec::new(),
            end: Box::new(|_| Box::pin(std::future::ready(Response::default()))),
            contract: None,
        };
        asked.extensions_mut().insert(Rest(Next::new(yes.into())));
        call(self.service.clone(), asked).await.status() != http::StatusCode::FORBIDDEN
    }

    fn with(layer: CsrfLayer<Refuse>) -> Self {
        let service = layer.layer(Inner::new());
        Self { layer, service }
    }
}

impl fmt::Debug for OwnSite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.layer.fmt(f)
    }
}

impl<S: Send + Sync + 'static> Policy<S> for OwnSite {
    fn describe(&self, contract: &mut Contract) {
        let reads = [Method::GET, Method::HEAD, Method::OPTIONS];
        if contract
            .method
            .as_ref()
            .is_none_or(|it| !reads.contains(it))
        {
            contract.refuses(403, ELSEWHERE);
        }
    }

    async fn around(&self, mut request: Request, _: &Arc<S>, next: Next) -> Response {
        #[cfg(feature = "websocket")]
        if crate::socket::is_asked(&request) {
            let is_own = self.knows(&request).await;
            request.extensions_mut().insert(Site(is_own));
        }
        request.extensions_mut().insert(Rest(next));
        call(self.service.clone(), request).await
    }
}

/// Whether the page that opens a WebSocket may, as the innermost policy says that has an
/// opinion.
#[cfg(feature = "websocket")]
#[derive(Clone, Copy)]
pub(crate) struct Site(pub(crate) bool);

/// Lets pages of every site open the [`WebSocket`](crate::WebSocket)s of these routes, also
/// if there is an [`OwnSite`] around them. For other requests it changes nothing.
///
/// It is for what everybody may see, or if the first message says who it is: the cookies that
/// come along are those of whoever looks at the page.
#[cfg(feature = "websocket")]
#[derive(Clone, Copy, Debug)]
pub struct AnySite;

#[cfg(feature = "websocket")]
impl<S: Send + Sync + 'static> Policy<S> for AnySite {
    fn describe(&self, _: &mut Contract) {}

    async fn around(&self, mut request: Request, _: &Arc<S>, next: Next) -> Response {
        request.extensions_mut().insert(Site(true));
        next.run(request).await
    }
}

/// Headers that tell browsers to be careful with the answers. One that an answer has
/// already stays as it is.
///
/// | Header | |
/// |---|---|
/// | `x-content-type-options: nosniff` | A browser takes a file for what it is said to be. |
/// | `x-frame-options: DENY` | No other page shows this one in itself. |
/// | `referrer-policy: same-origin` | Other sites do not see which page led to them. |
/// | `content-security-policy` | Scripts, styles and everything else come from this host only, and not from inside of the page. |
///
/// The last one is for pages: if yours need more, say what with [`with`](Self::with).
#[derive(Clone, Debug)]
pub struct SafeHeaders(HeaderMap);

impl Default for SafeHeaders {
    fn default() -> Self {
        Self::new()
    }
}

impl SafeHeaders {
    /// Those in the table.
    pub fn new() -> Self {
        let policy = "default-src 'self'; base-uri 'self'; form-action 'self'; \
                      frame-ancestors 'none'; object-src 'none'";
        Self(HeaderMap::new())
            .with(X_CONTENT_TYPE_OPTIONS, "nosniff")
            .with(X_FRAME_OPTIONS, "DENY")
            .with(REFERRER_POLICY, "same-origin")
            .with(CONTENT_SECURITY_POLICY, policy)
    }

    /// Browsers do not come without HTTPS any more, for a year. Say this once every
    /// address of the host has it: there is no way back before the year is over.
    #[must_use]
    pub fn https_only(self) -> Self {
        self.with(STRICT_TRANSPORT_SECURITY, "max-age=31536000")
    }

    /// This one too, or instead of the one with this name.
    ///
    /// # Panics
    ///
    /// If the value cannot be in a header.
    #[must_use]
    pub fn with(mut self, name: HeaderName, value: &str) -> Self {
        let written = HeaderValue::from_str(value);
        let written = written.unwrap_or_else(|_| panic!("{value:?} cannot be in a header"));
        self.0.insert(name, written);
        self
    }
}

impl<S: Send + Sync + 'static> Policy<S> for SafeHeaders {
    /// They say nothing to a program.
    fn describe(&self, _: &mut Contract) {}

    async fn around(&self, request: Request, _: &Arc<S>, next: Next) -> Response {
        let mut response = next.run(request).await;
        let headers = response.headers_mut();
        for (name, value) in &self.0 {
            headers.entry(name).or_insert_with(|| value.clone());
        }
        response
    }
}

/// How many bytes the body of a request can have. Without it, a handler reads up to 2 MiB,
/// and a [`Body`](crate::Body) has no limit. That of an inner group counts, not that
/// around it.
///
/// It is not for a borrowed [`service`](crate::Routes::service), which reads the body
/// itself.
#[derive(Clone, Copy, Debug)]
pub struct BodyLimit(pub usize);

impl<S: Send + Sync + 'static> Policy<S> for BodyLimit {
    fn describe(&self, contract: &mut Contract) {
        if contract.body.is_some() {
            contract.refuses(413, "the body is too large");
        }
    }

    async fn around(&self, mut request: Request, _: &Arc<S>, next: Next) -> Response {
        request.extensions_mut().insert(*self);
        next.run(request).await
    }
}

/// How long the policies after it, the arguments and the handler may take. Then they are
/// dropped where they wait, as if the client had gone away, and the answer is a 503.
///
/// What they did before that stays done, and so does an execution they have started: that one
/// belongs to its runner. A body that is sent after the answer has begun, such as an
/// [`Sse`](crate::Sse), is not meant. The limit of an inner group cannot be longer than that
/// around it.
#[derive(Clone, Copy, Debug)]
pub struct TimeLimit(pub Duration);

const TOO_LONG: &str = "it took too long";

impl<S: Send + Sync + 'static> Policy<S> for TimeLimit {
    fn describe(&self, contract: &mut Contract) {
        contract.refuses(503, TOO_LONG);
    }

    async fn around(&self, request: Request, _: &Arc<S>, next: Next) -> Response {
        let answered = tokio::time::timeout(self.0, next.run(request)).await;
        answered.unwrap_or_else(|_| Problem::new(503, TOO_LONG).into_response())
    }
}
