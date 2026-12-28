use crate::{FromRequest, Problem, Reply, Request, Response};
use http::header::ALLOW;
use http::{HeaderValue, Method};
use std::fmt;
use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// An async function whose arguments are [`FromRequest`] and whose result is a
/// [`Reply`]. `Args` only tells functions with different arguments apart.
pub trait Handler<S, Args>: Clone + Send + Sync + 'static {
    /// Takes the arguments out of the request, from left to right, and calls
    /// the function.
    fn call(
        self,
        request: Request,
        state: Arc<S>,
    ) -> impl Future<Output = Response> + Send + 'static;
}

macro_rules! handler {
    ($($arg:ident)*) => {
        #[allow(non_snake_case, unused_mut, unused_variables)]
        impl<S, F, Fut, R, $($arg,)*> Handler<S, ($($arg,)*)> for F
        where
            S: Send + Sync + 'static,
            F: Fn($($arg),*) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: Reply + 'static,
            $($arg: FromRequest<S>,)*
        {
            async fn call(self, mut request: Request, state: Arc<S>) -> Response {
                $(let $arg = match $arg::from_request(&mut request, &state).await {
                    Ok(value) => value,
                    Err(response) => return response,
                };)*
                self($($arg),*).await.into_response()
            }
        }
    };
}
handler!();
handler!(T1);
handler!(T1 T2);
handler!(T1 T2 T3);
handler!(T1 T2 T3 T4);
handler!(T1 T2 T3 T4 T5);
handler!(T1 T2 T3 T4 T5 T6);
handler!(T1 T2 T3 T4 T5 T6 T7);
handler!(T1 T2 T3 T4 T5 T6 T7 T8);

type Call<S> = Box<dyn Fn(Request, Arc<S>) -> BoxFuture<Response> + Send + Sync>;

/// The handlers of one path.
struct Place<S> {
    path: String,
    calls: Vec<(Method, Call<S>)>,
}

/// Which handler answers what.
pub struct Routes<S> {
    places: Vec<Place<S>>,
    find: matchit::Router<usize>,
}

impl<S> Default for Routes<S> {
    fn default() -> Self {
        Self {
            places: Vec::new(),
            find: matchit::Router::new(),
        }
    }
}

impl<S> fmt::Debug for Routes<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut routes = f.debug_set();
        for place in &self.places {
            for (method, _) in &place.calls {
                routes.entry(&format_args!("{method} {}", place.path));
            }
        }
        routes.finish()
    }
}

impl<S: Send + Sync + 'static> Routes<S> {
    /// No routes yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Answers `GET`, and `HEAD` without the body.
    ///
    /// # Panics
    ///
    /// If the path does not begin with `/`, or there is an answer for it
    /// already. So does every other method. `/orders/new` and `/orders/{id}`
    /// can be there together: a name that is written out comes first.
    #[must_use]
    pub fn get<Args, H: Handler<S, Args>>(self, path: &str, handler: H) -> Self {
        self.on(Method::GET, path, handler)
    }

    /// Answers `POST`.
    #[must_use]
    pub fn post<Args, H: Handler<S, Args>>(self, path: &str, handler: H) -> Self {
        self.on(Method::POST, path, handler)
    }

    fn on<Args, H: Handler<S, Args>>(mut self, method: Method, path: &str, handler: H) -> Self {
        assert!(
            path.starts_with('/'),
            "the path {path:?} has no / at its beginning"
        );
        let known = self.places.iter().position(|place| place.path == path);
        let index = known.unwrap_or_else(|| {
            let index = self.places.len();
            if let Err(error) = self.find.insert(path, index) {
                panic!("the path {path:?} cannot be used: {error}");
            }
            self.places.push(Place {
                path: path.to_owned(),
                calls: Vec::new(),
            });
            index
        });
        let calls = &mut self.places[index].calls;
        assert!(
            calls.iter().all(|call| call.0 != method),
            "{method} {path} has two handlers"
        );
        let call = move |request, state| -> BoxFuture<Response> {
            Box::pin(handler.clone().call(request, state))
        };
        calls.push((method, Box::new(call)));
        self
    }

    pub(crate) async fn answer(&self, request: Request, state: &Arc<S>) -> Response {
        let Ok(found) = self.find.at(request.uri().path()) else {
            return Problem::new(404, "there is nothing here").into_response();
        };
        let calls = &self.places[*found.value].calls;
        let of = |method: &Method| calls.iter().find(|call| call.0 == *method);
        let method = request.method();
        let call = of(method).or_else(|| of(&Method::GET).filter(|_| method == Method::HEAD));
        match call {
            // The server leaves out the body of an answer to `HEAD`.
            Some((_, call)) => caught(call(request, state.clone())).await,
            None => not_allowed(calls.iter().map(|call| &call.0)),
        }
    }
}

/// A handler that panics is one bad answer, and the connection goes on.
async fn caught(mut call: BoxFuture<Response>) -> Response {
    poll_fn(|cx| {
        let poll = catch_unwind(AssertUnwindSafe(|| call.as_mut().poll(cx)));
        poll.unwrap_or_else(|_| {
            tracing::error!("a handler panicked");
            Poll::Ready(Problem::new(500, "something went wrong").into_response())
        })
    })
    .await
}

fn not_allowed<'a>(allowed: impl Iterator<Item = &'a Method>) -> Response {
    let mut names = Vec::new();
    for method in allowed {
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
