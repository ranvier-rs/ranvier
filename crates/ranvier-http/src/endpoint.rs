use crate::extract::Found;
use crate::policy::{Answered, Link, Next, Way};
use crate::{Body, Problem, Reply, Request, Response};
use bytes::Bytes;
use http::header::ALLOW;
use http::{HeaderValue, Method};
use std::convert::Infallible;
use std::fmt;
use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower_service::Service;

/// Routes that can answer. It is cheap to clone.
///
/// A [`Server`](crate::Server) serves one. It is also a service of `tower`, so that
/// it can be a part of another application, and a test can ask it without a
/// connection:
///
/// ```
/// use ranvier_http::{Body, Endpoint, Request, Routes};
///
/// # async fn hello() -> &'static str { "hello" }
/// # tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
/// let endpoint = Endpoint::from(Routes::new().get("/", hello));
/// let mut answer = endpoint.ask(Request::new(Body::empty())).await;
/// assert_eq!(answer.status(), 200);
/// assert_eq!(answer.body_mut().read(100).await.unwrap(), "hello");
/// # });
/// ```
#[derive(Clone)]
pub struct Endpoint {
    /// The layers that are around all of it, if there are any.
    outside: Option<Arc<Way>>,
    table: Arc<Table>,
}

struct Table {
    find: matchit::Router<Vec<usize>>,
    ways: Vec<Arc<Way>>,
    /// For what has no route.
    policies: Vec<Arc<dyn Link>>,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Endpoint({} routes)", self.table.ways.len())
    }
}

impl Endpoint {
    pub(crate) fn new(
        layers: Vec<Arc<dyn Link>>,
        policies: Vec<Arc<dyn Link>>,
        ways: Vec<Way>,
        find: matchit::Router<Vec<usize>>,
    ) -> Self {
        let table = Arc::new(Table {
            find,
            ways: ways.into_iter().map(Arc::new).collect(),
            policies,
        });
        let outside = (!layers.is_empty()).then(|| {
            let table = table.clone();
            Arc::new(Way {
                links: layers,
                end: Box::new(move |request| table.find(request)),
                contract: None,
            })
        });
        Self { outside, table }
    }

    /// Answers a request. This never fails: whatever goes wrong is an answer.
    pub async fn ask(&self, request: Request) -> Response {
        let answer = match &self.outside {
            Some(way) => Next::new(way.clone()).go(request),
            None => self.table.find(request),
        };
        caught(answer).await
    }
}

impl Table {
    fn find(&self, mut request: Request) -> crate::policy::BoxFuture<Response> {
        let Ok(found) = self.find.at(request.uri().path()) else {
            return self.nothing(
                Problem::new(404, "there is nothing here").into_response(),
                request,
            );
        };
        let method = request.method();
        let of = |method: Option<&Method>| {
            let mut ways = found.value.iter().map(|index| &self.ways[*index]);
            ways.find(|way| {
                let contract = way.contract.as_ref();
                contract.is_some_and(|it| it.method.as_ref() == method)
            })
        };
        // The server leaves out the body of an answer to `HEAD`.
        let is_head = method == Method::HEAD;
        let way = of(Some(method))
            .or_else(|| of(Some(&Method::GET)).filter(|_| is_head))
            .or_else(|| of(None));
        let Some(way) = way.cloned() else {
            let refusal = self.not_allowed(found.value);
            return self.nothing(refusal, request);
        };
        if !found.params.is_empty() {
            let params = found.params.iter();
            let params = params.map(|(name, value)| (name.to_owned(), value.to_owned()));
            let params = Found(params.collect());
            request.extensions_mut().insert(params);
        }
        Next::new(way).go(request)
    }

    /// The policies see that too: one that asks who it is does not tell others what
    /// there is.
    fn nothing(&self, refusal: Response, request: Request) -> crate::policy::BoxFuture<Response> {
        if self.policies.is_empty() {
            return Box::pin(std::future::ready(refusal));
        }
        let refusal = std::sync::Mutex::new(Some(refusal));
        let way = Way {
            links: self.policies.clone(),
            end: Box::new(move |_| {
                let mut refusal = refusal.lock().unwrap_or_else(|error| error.into_inner());
                let refusal = refusal.take();
                let refusal = refusal
                    .unwrap_or_else(|| Problem::new(404, "there is nothing here").into_response());
                Box::pin(std::future::ready(refusal))
            }),
            contract: None,
        };
        Next::new(Arc::new(way)).go(request)
    }

    fn not_allowed(&self, ways: &[usize]) -> Response {
        let mut names = Vec::new();
        let contracts = ways
            .iter()
            .filter_map(|way| self.ways[*way].contract.as_ref());
        for method in contracts.filter_map(|contract| contract.method.as_ref()) {
            names.push(method.as_str());
            if method == Method::GET {
                names.push("HEAD");
            }
        }
        let mut response = Problem::new(405, "this cannot be done here").into_response();
        if let Ok(names) = HeaderValue::from_str(&names.join(", ")) {
            response.headers_mut().insert(ALLOW, names);
        }
        response
    }
}

/// A handler that panics is one bad answer, and the connection goes on.
pub(crate) async fn caught(call: impl Future<Output = Response>) -> Response {
    let mut call = pin!(call);
    poll_fn(|cx| {
        let poll = catch_unwind(AssertUnwindSafe(|| call.as_mut().poll(cx)));
        poll.unwrap_or_else(|_| {
            tracing::error!("a handler panicked");
            Poll::Ready(Problem::new(500, "something went wrong").into_response())
        })
    })
    .await
}

impl<B> Service<http::Request<B>> for Endpoint
where
    B: http_body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Answered;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<B>) -> Answered {
        let endpoint = self.clone();
        let request = request.map(Body::new);
        Answered(Box::pin(async move { endpoint.ask(request).await }))
    }
}
