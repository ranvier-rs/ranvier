use crate::body::BoxError;
use crate::contract::Contract;
use crate::endpoint::caught;
use crate::{Body, FromRequest, Problem, Reply, Request, Response};
use bytes::Bytes;
use std::convert::Infallible;
use std::fmt;
use std::future::poll_fn;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_layer::Layer;
use tower_service::Service;

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub(crate) type Call = Box<dyn Fn(Request) -> BoxFuture<Response> + Send + Sync>;

/// Something that is done around the handlers of some routes, such as
/// [`require`](crate::Routes::require).
///
/// It runs once the route is known, before the arguments of the handler are taken,
/// and can take the same values as they do, with [`FromRequest::take`]. What it may
/// answer itself is in the contract, which a borrowed
/// [`layer`](crate::Routes::layer) cannot do.
///
/// ```
/// use ranvier_http::{Contract, Next, Policy, Problem, Reply, Request, Response, Routes};
/// use std::sync::Arc;
///
/// /// Only so many bytes, if the client says how many there are.
/// struct Small(u64);
///
/// impl<S: Send + Sync + 'static> Policy<S> for Small {
///     fn describe(&self, contract: &mut Contract) {
///         contract.refuses(413, "the body is too large");
///     }
///
///     async fn around(&self, request: Request, _: &Arc<S>, next: Next) -> Response {
///         if http_body::Body::size_hint(request.body()).lower() > self.0 {
///             return Problem::new(413, "the body is too large").into_response();
///         }
///         next.run(request).await
///     }
/// }
///
/// # async fn hello() -> &'static str { "hello" }
/// let routes: Routes<()> = Routes::new().get("/", hello).policy(Small(100));
/// ```
pub trait Policy<S>: Send + Sync + 'static {
    /// Adds to the contract of a route what this reads, and what it can answer.
    fn describe(&self, contract: &mut Contract);

    /// Answers, or lets [`next`](Next::run) do so, and can change what comes and
    /// what goes.
    fn around(
        &self,
        request: Request,
        state: &Arc<S>,
        next: Next,
    ) -> impl Future<Output = Response> + Send;
}

/// The rest of the way of a request, to its handler and back.
#[derive(Clone)]
pub struct Next {
    way: Arc<Way>,
    at: usize,
}

/// Everything that a request to one route goes through.
pub(crate) struct Way {
    pub(crate) links: Vec<Arc<dyn Link>>,
    pub(crate) end: Call,
    pub(crate) contract: Option<Contract>,
}

/// What is around the rest.
pub(crate) trait Link: Send + Sync {
    fn run(self: Arc<Self>, request: Request, next: Next) -> BoxFuture<Response>;
}

impl Next {
    pub(crate) fn new(way: Arc<Way>) -> Self {
        Self { way, at: 0 }
    }

    /// The route the request is for. Nothing if there is none for its path and its
    /// method: what follows then is that answer.
    pub fn contract(&self) -> Option<&Contract> {
        self.way.contract.as_ref()
    }

    /// Goes on. It does so to the end also if it runs in a task of its own.
    pub async fn run(self, request: Request) -> Response {
        self.go(request).await
    }

    pub(crate) fn go(mut self, request: Request) -> BoxFuture<Response> {
        match self.way.links.get(self.at).cloned() {
            Some(link) => {
                self.at += 1;
                link.run(request, self)
            }
            None => (self.way.end)(request),
        }
    }
}

impl fmt::Debug for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.contract().map(|contract| &contract.path);
        f.debug_tuple("Next").field(&path).finish()
    }
}

/// A policy whose state is not there yet.
pub(crate) trait AnyPolicy<S>: Send + Sync {
    fn describe(&self, contract: &mut Contract);
    fn with_state(self: Arc<Self>, state: &Arc<S>) -> Arc<dyn Link>;
}

struct Bound<P, S> {
    policy: Arc<P>,
    state: Arc<S>,
}

impl<S: Send + Sync + 'static, P: Policy<S>> AnyPolicy<S> for P {
    fn describe(&self, contract: &mut Contract) {
        Policy::describe(self, contract);
    }

    fn with_state(self: Arc<Self>, state: &Arc<S>) -> Arc<dyn Link> {
        Arc::new(Bound {
            policy: self,
            state: state.clone(),
        })
    }
}

impl<S: Send + Sync + 'static, P: Policy<S>> Link for Bound<P, S> {
    fn run(self: Arc<Self>, request: Request, next: Next) -> BoxFuture<Response> {
        // Whatever is around it sees an answer also if it panics.
        Box::pin(caught(async move {
            self.policy.around(request, &self.state, next).await
        }))
    }
}

/// See [`Routes::require`](crate::Routes::require).
pub(crate) struct Require<G>(pub(crate) PhantomData<fn() -> G>);

impl<S: Send + Sync + 'static, G: FromRequest<S>> Policy<S> for Require<G> {
    fn describe(&self, contract: &mut Contract) {
        G::describe(contract);
    }

    async fn around(&self, mut request: Request, state: &Arc<S>, next: Next) -> Response {
        match G::take(&mut request, state).await {
            Ok(_) => next.run(request).await,
            Err(response) => response,
        }
    }
}

/// What a [`layer`](crate::Routes::layer) is put around: the rest of the way of a
/// request.
#[derive(Clone, Debug)]
pub struct Inner(());

/// The rest of the way, while a layer has the request.
#[derive(Clone)]
pub(crate) struct Rest(pub(crate) Next);

impl Inner {
    pub(crate) fn new() -> Self {
        Self(())
    }
}

struct Layered<T>(T);

/// The layer is applied once: one that counts, counts for all routes together.
pub(crate) fn layered<L, B>(layer: &L) -> Arc<dyn Link>
where
    L: Layer<Inner>,
    L::Service: Service<Request, Response = http::Response<B>, Error: Into<BoxError>, Future: Send>
        + Clone
        + Send
        + Sync
        + 'static,
    B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    Arc::new(Layered(layer.layer(Inner::new())))
}

impl<T, B> Link for Layered<T>
where
    T: Service<Request, Response = http::Response<B>, Error: Into<BoxError>, Future: Send>
        + Clone
        + Send
        + Sync
        + 'static,
    B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    fn run(self: Arc<Self>, mut request: Request, next: Next) -> BoxFuture<Response> {
        request.extensions_mut().insert(Rest(next));
        Box::pin(caught(call(self.0.clone(), request)))
    }
}

/// Asks a borrowed service. An error of it is a 500.
pub(crate) async fn call<T, B>(mut service: T, request: Request) -> Response
where
    T: Service<Request, Response = http::Response<B>, Error: Into<BoxError>>,
    B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    let ready = poll_fn(|cx| service.poll_ready(cx).map_err(Into::<BoxError>::into)).await;
    let answer = match ready {
        Ok(()) => service.call(request).await.map_err(Into::into),
        Err(error) => Err(error),
    };
    match answer {
        Ok(response) => response.map(Body::new),
        Err(error) => {
            tracing::error!(error, "a layer or a service failed");
            Problem::new(500, "something went wrong").into_response()
        }
    }
}

impl<B> Service<http::Request<B>> for Inner
where
    B: http_body::Body<Data = Bytes, Error: Into<BoxError>> + Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Answered;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: http::Request<B>) -> Answered {
        let next = request.extensions_mut().remove::<Rest>();
        Answered(match next {
            Some(Rest(next)) => next.go(request.map(Body::new)),
            None => Box::pin(async {
                tracing::error!("a layer has passed on a request without its extensions");
                Problem::new(500, "something went wrong").into_response()
            }),
        })
    }
}

/// The answer that is on its way.
pub struct Answered(pub(crate) BoxFuture<Response>);

impl fmt::Debug for Answered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Answered")
    }
}

impl Future for Answered {
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.get_mut().0.as_mut().poll(cx).map(Ok)
    }
}
