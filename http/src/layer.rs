//! The tower boundary of [`HttpIngress`](crate::ingress::HttpIngress).
//!
//! Every request passes `connection → layers → dispatcher`. A layer wraps the
//! whole dispatcher (health endpoints, unmatched paths and the fallback
//! included) and its type is erased when it is added, so the builder keeps one
//! type however many layers it holds.

use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::BodyExt;
use http_body_util::combinators::UnsyncBoxBody;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::ServiceExt;
use tower_layer::Layer;
use tower_service::Service;

use crate::response::json_error_response;

/// The error type of a request or response [`Body`].
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// The body type at the tower boundary, for requests and responses.
///
/// Frames pass through one by one; wrapping a streaming body does not buffer
/// it. `Body::default()` is empty, which `tower-http`'s CORS and timeout
/// layers rely on.
pub struct Body(UnsyncBoxBody<Bytes, BoxError>);

impl Body {
    /// Wrap any body of `Bytes` frames.
    ///
    /// A `Body` is returned as it is. Errors are boxed once, so the source
    /// error (for example a length limit) stays recognizable.
    pub fn new<B>(body: B) -> Self
    where
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        let mut body = Some(body);
        if let Some(same) = (&mut body as &mut dyn std::any::Any).downcast_mut::<Option<Body>>()
            && let Some(same) = same.take()
        {
            return same;
        }
        match body {
            Some(body) => Self(body.map_err(Into::into).boxed_unsync()),
            None => Self::empty(),
        }
    }

    /// An empty body.
    pub fn empty() -> Self {
        Self::from(Bytes::new())
    }
}

impl Default for Body {
    fn default() -> Self {
        Self::empty()
    }
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Body")
    }
}

macro_rules! body_from_bytes {
    ($($source:ty),*) => {$(
        impl From<$source> for Body {
            fn from(content: $source) -> Self {
                Self::new(http_body_util::Full::new(Bytes::from(content)))
            }
        }
    )*};
}
body_from_bytes!(Bytes, Vec<u8>, String, &'static str);

impl http_body::Body for Body {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, BoxError>>> {
        Pin::new(&mut self.0).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.0.size_hint()
    }
}

pub(crate) type RouteFuture =
    Pin<Box<dyn Future<Output = Result<Response<Body>, Infallible>> + Send>>;

/// The type-erased service a layer wraps.
///
/// It accepts any request body, so layers that change the body type (such as
/// `tower_http::limit::RequestBodyLimitLayer`) fit without an adapter. It is
/// always ready: readiness of the wrapped service is awaited in the call.
#[derive(Clone)]
pub struct Route(Arc<dyn Fn(Request<Body>) -> RouteFuture + Send + Sync>);

impl Route {
    pub(crate) fn from_fn<F>(call: F) -> Self
    where
        F: Fn(Request<Body>) -> RouteFuture + Send + Sync + 'static,
    {
        Self(Arc::new(call))
    }

    /// Erase a tower service. Its error becomes a `500` response, so a layer
    /// that wants another status has to answer with a response.
    pub(crate) fn from_service<S, B>(service: S) -> Self
    where
        S: Service<Request<Body>, Response = Response<B>> + Clone + Send + Sync + 'static,
        S::Error: Into<BoxError>,
        S::Future: Send + 'static,
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        Self::from_fn(move |request| {
            let service = service.clone();
            Box::pin(async move {
                match service.oneshot(request).await {
                    Ok(response) => Ok(response.map(Body::new)),
                    Err(error) => {
                        let error: BoxError = error.into();
                        tracing::error!(error = %error, "HTTP layer failed");
                        Ok(json_error_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Internal server error",
                        )
                        .map(Body::new))
                    }
                }
            })
        })
    }

    pub(crate) fn run(&self, request: Request<Body>) -> RouteFuture {
        (self.0)(request)
    }
}

impl std::fmt::Debug for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Route")
    }
}

impl<B> Service<Request<B>> for Route
where
    B: http_body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response<Body>, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        self.run(request.map(Body::new))
    }
}

/// One added layer. It runs once, when the service is assembled.
pub(crate) type LayerFn = Box<dyn FnOnce(Route) -> Route + Send + Sync>;

pub(crate) fn erase_layer<L, B>(layer: L) -> LayerFn
where
    L: Layer<Route> + Send + Sync + 'static,
    L::Service: Service<Request<Body>, Response = Response<B>> + Clone + Send + Sync + 'static,
    <L::Service as Service<Request<Body>>>::Error: Into<BoxError>,
    <L::Service as Service<Request<Body>>>::Future: Send + 'static,
    B: http_body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    Box::new(move |inner| Route::from_service(layer.layer(inner)))
}
