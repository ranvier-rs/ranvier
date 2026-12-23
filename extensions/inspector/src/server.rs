//! HTTP side of the Inspector on hyper and tower: the route table, request
//! reading, responses, bearer authentication and the connection loop.

use crate::{PRINCIPAL_HEADER, auth};
use bytes::Bytes;
use http::{HeaderMap, HeaderValue, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::server::graceful::GracefulShutdown;
use hyper_util::service::TowerToHyperService;
use ranvier_core::cancellation::CancellationToken;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::convert::Infallible;
use std::io::ErrorKind;
use std::time::Duration;
use tower::{Service, ServiceExt, service_fn};

/// JSON request bodies up to this size are read; a larger one gets 413.
const BODY_LIMIT: usize = 2 * 1024 * 1024;

pub(crate) type HttpResponse = Response<Full<Bytes>>;

pub(crate) fn json<T: Serialize>(status: StatusCode, value: &T) -> HttpResponse {
    match serde_json::to_vec(value) {
        Ok(body) => respond(status, "application/json", body),
        Err(error) => text(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
    }
}

pub(crate) fn respond(
    status: StatusCode,
    content_type: &'static str,
    body: impl Into<Bytes>,
) -> HttpResponse {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn text(status: StatusCode, message: String) -> HttpResponse {
    respond(status, "text/plain; charset=utf-8", message)
}

fn empty(status: StatusCode) -> HttpResponse {
    let mut response = Response::new(Full::default());
    *response.status_mut() = status;
    response
}

/// The response that ends a request early; lets handlers use `?`.
pub(crate) struct Rejection(pub(crate) HttpResponse);

impl From<(StatusCode, Value)> for Rejection {
    fn from((status, body): (StatusCode, Value)) -> Self {
        Self(json(status, &body))
    }
}

pub(crate) type HandlerResult = Result<HttpResponse, Rejection>;

/// Which surface policy flag serves a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Surface {
    Public,
    Internal,
    Ops,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    Healthz,
    Schematic,
    Metrics,
    State,
    Resume,
    Dlq,
    Stalls,
    StoredTraces,
    Lineage,
    Open,
    Diagnosis,
    Action,
    Approvals,
    Approve,
    Reject,
}

/// Every route of the Inspector. A `:name` segment matches one non-empty path
/// segment; a route has at most one. `scripts/studio-routes.mjs` of the
/// workspace reads this table.
#[rustfmt::skip]
pub(crate) static ROUTES: [(Surface, Method, &str, Endpoint); 15] = [
    (Surface::Public,   Method::GET,  "/healthz", Endpoint::Healthz),
    (Surface::Public,   Method::GET,  "/schematic", Endpoint::Schematic),
    (Surface::Public,   Method::GET,  "/metrics", Endpoint::Metrics),
    (Surface::Internal, Method::GET,  "/api/v1/state/:trace_id", Endpoint::State),
    (Surface::Internal, Method::POST, "/api/v1/state/:trace_id/resume", Endpoint::Resume),
    (Surface::Internal, Method::GET,  "/api/v1/dlq", Endpoint::Dlq),
    (Surface::Internal, Method::GET,  "/api/v1/stalls", Endpoint::Stalls),
    (Surface::Internal, Method::GET,  "/api/v1/traces/stored", Endpoint::StoredTraces),
    (Surface::Internal, Method::GET,  "/api/v1/lineage/:trace_id", Endpoint::Lineage),
    (Surface::Ops,      Method::GET,  "/api/v1/open", Endpoint::Open),
    (Surface::Ops,      Method::GET,  "/api/v1/diagnosis/:trace_id", Endpoint::Diagnosis),
    (Surface::Ops,      Method::POST, "/api/v1/actions/:trace_id", Endpoint::Action),
    (Surface::Ops,      Method::GET,  "/api/v1/approvals", Endpoint::Approvals),
    (Surface::Ops,      Method::POST, "/api/v1/approvals/:id/approve", Endpoint::Approve),
    (Surface::Ops,      Method::POST, "/api/v1/approvals/:id/reject", Endpoint::Reject),
];

/// A matched route.
pub(crate) struct Route {
    pub(crate) surface: Surface,
    pub(crate) endpoint: Endpoint,
    /// The decoded `:name` path segment; empty when the route has none.
    pub(crate) parameter: String,
}

/// Finds the route of a request among the served surfaces. The error is the
/// response for an unknown path (404) or another method on a known one (405).
pub(crate) fn find_route(
    method: &Method,
    path: &str,
    served: impl Fn(Surface) -> bool,
) -> Result<Route, HttpResponse> {
    let mut allowed = None;
    for (surface, route_method, pattern, endpoint) in &ROUTES {
        if !served(*surface) {
            continue;
        }
        let Some(parameter) = match_path(pattern, path) else {
            continue;
        };
        // hyper sends the headers of a GET response to a HEAD request.
        if method == route_method || (method == Method::HEAD && route_method == Method::GET) {
            let parameter = percent_encoding::percent_decode_str(parameter)
                .decode_utf8()
                .map_err(|_| {
                    text(
                        StatusCode::BAD_REQUEST,
                        "Invalid UTF-8 in the path parameter".to_owned(),
                    )
                })?;
            return Ok(Route {
                surface: *surface,
                endpoint: *endpoint,
                parameter: parameter.into_owned(),
            });
        }
        allowed = Some(if route_method == Method::GET {
            "GET,HEAD"
        } else {
            "POST"
        });
    }
    match allowed {
        Some(methods) => {
            let mut response = empty(StatusCode::METHOD_NOT_ALLOWED);
            response
                .headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static(methods));
            Err(response)
        }
        None => Err(empty(StatusCode::NOT_FOUND)),
    }
}

/// The value of the pattern's `:name` segment (`""` without one), or `None`
/// when the path does not match.
fn match_path<'a>(pattern: &str, path: &'a str) -> Option<&'a str> {
    let mut parameter = "";
    let mut segments = path.split('/');
    for expected in pattern.split('/') {
        let actual = segments.next()?;
        if expected.starts_with(':') {
            if actual.is_empty() {
                return None;
            }
            parameter = actual;
        } else if expected != actual {
            return None;
        }
    }
    segments.next().is_none().then_some(parameter)
}

/// A routed request.
pub(crate) struct ApiRequest {
    parts: http::request::Parts,
    body: Incoming,
    /// The decoded `:name` path segment; empty when the route has none.
    pub(crate) parameter: String,
}

impl ApiRequest {
    pub(crate) fn new(request: Request<Incoming>, parameter: String) -> Self {
        let (parts, body) = request.into_parts();
        Self {
            parts,
            body,
            parameter,
        }
    }

    pub(crate) fn headers(&self) -> &HeaderMap {
        &self.parts.headers
    }

    /// Who the bearer token belongs to; set by [`require_bearer_auth`].
    pub(crate) fn authenticated(&self) -> Option<&auth::Authenticated> {
        self.parts.extensions.get()
    }

    pub(crate) fn query<T: DeserializeOwned>(&self) -> Result<T, Rejection> {
        serde_urlencoded::from_str(self.parts.uri.query().unwrap_or_default()).map_err(|error| {
            Rejection(text(
                StatusCode::BAD_REQUEST,
                format!("Failed to deserialize query string: {error}"),
            ))
        })
    }

    /// Reads the JSON body: 415 without a JSON content type, 413 over the
    /// limit, 400 for malformed JSON, 422 for JSON of another shape.
    pub(crate) async fn json<T: DeserializeOwned>(self) -> Result<T, Rejection> {
        let reject = |status, message| Rejection(text(status, message));
        if !has_json_content_type(&self.parts.headers) {
            return Err(reject(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected request with `Content-Type: application/json`".to_owned(),
            ));
        }
        let body = match Limited::new(self.body, BODY_LIMIT).collect().await {
            Ok(body) => body.to_bytes(),
            Err(error) => {
                let status = if error.is::<LengthLimitError>() {
                    StatusCode::PAYLOAD_TOO_LARGE
                } else {
                    StatusCode::BAD_REQUEST
                };
                return Err(reject(
                    status,
                    format!("Failed to buffer the request body: {error}"),
                ));
            }
        };
        serde_json::from_slice(&body).map_err(|error| {
            if error.is_data() {
                reject(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("Failed to deserialize the JSON body into the target type: {error}"),
                )
            } else {
                reject(
                    StatusCode::BAD_REQUEST,
                    format!("Failed to parse the request body as JSON: {error}"),
                )
            }
        })
    }
}

fn has_json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let media_type = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    media_type
        .strip_prefix("application/")
        .is_some_and(|subtype| subtype == "json" || subtype.ends_with("+json"))
}

/// Puts bearer authentication in front of `inner`, for every path including
/// unknown ones. `OPTIONS` passes, so that CORS preflight works.
pub(crate) fn require_bearer_auth<S>(
    bearer_auth: auth::BearerAuth,
    inner: S,
) -> impl Service<Request<Incoming>, Response = HttpResponse, Error = Infallible, Future: Send>
+ Clone
+ Send
+ 'static
where
    S: Service<Request<Incoming>, Response = HttpResponse, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send,
{
    service_fn(move |mut request: Request<Incoming>| {
        let inner = inner.clone();
        let admitted = if request.method() == Method::OPTIONS {
            Ok(())
        } else {
            authenticate(&bearer_auth, &mut request)
        };
        async move {
            match admitted {
                Ok(()) => inner.oneshot(request).await,
                Err(Rejection(response)) => Ok(response),
            }
        }
    })
}

/// Checks the bearer token and binds the request to its principal: the role
/// header becomes the granted role and [`PRINCIPAL_HEADER`] the principal.
fn authenticate<B>(
    bearer_auth: &auth::BearerAuth,
    request: &mut Request<B>,
) -> Result<(), Rejection> {
    let authenticated = bearer_auth.authenticate(request.headers())?;
    let headers = request.headers_mut();
    headers.remove(PRINCIPAL_HEADER);
    if let auth::Authenticated::Principal {
        principal, role, ..
    } = &authenticated
    {
        let claimed = headers
            .get("x-ranvier-role")
            .map(|value| value.to_str().unwrap_or("invalid"));
        let role = auth::BearerAuth::bound_role(claimed, *role)?;
        headers.insert("x-ranvier-role", HeaderValue::from_static(role.as_str()));
        let principal = HeaderValue::from_str(principal)
            .map_err(|_| crate::policy_error(StatusCode::UNAUTHORIZED, "invalid_principal"))?;
        headers.insert(PRINCIPAL_HEADER, principal);
    }
    request.extensions_mut().insert(authenticated);
    Ok(())
}

/// Serves HTTP/1.1 connections until `shutdown` is cancelled, then stops
/// accepting, lets every request in progress finish and returns.
pub(crate) async fn serve<S>(
    listener: tokio::net::TcpListener,
    service: S,
    shutdown: Option<CancellationToken>,
) where
    S: Service<Request<Incoming>, Response = HttpResponse, Error = Infallible>
        + Clone
        + Send
        + 'static,
    S::Future: Send,
{
    let connections = GracefulShutdown::new();
    let shutdown = async move {
        match shutdown {
            Some(token) => {
                token.cancelled().await;
            }
            None => std::future::pending().await,
        }
    };
    tokio::pin!(shutdown);
    loop {
        let stream = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    // A peer that went away is not the listener's problem. For
                    // others (such as too many open files), wait and try again.
                    if !matches!(
                        error.kind(),
                        ErrorKind::ConnectionRefused
                            | ErrorKind::ConnectionAborted
                            | ErrorKind::ConnectionReset
                    ) {
                        tracing::error!(%error, "Inspector could not accept a connection");
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let connection = http1::Builder::new().serve_connection(
            TokioIo::new(stream),
            TowerToHyperService::new(service.clone()),
        );
        let connection = connections.watch(connection);
        tokio::spawn(async move {
            if let Err(error) = connection.await {
                tracing::debug!(%error, "Inspector connection ended with an error");
            }
        });
    }
    drop(listener);
    connections.shutdown().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_matches_segment_by_segment() {
        assert_eq!(match_path("/healthz", "/healthz"), Some(""));
        assert_eq!(match_path("/healthz", "/healthz/"), None);
        assert_eq!(match_path("/a/:id/b", "/a/x%2Fy/b"), Some("x%2Fy"));
        assert_eq!(match_path("/a/:id/b", "/a//b"), None);
        assert_eq!(match_path("/a/:id", "/a/x/b"), None);
        assert_eq!(match_path("/a/:id/b", "/a/x"), None);
    }

    #[test]
    fn a_route_is_found_by_surface_method_and_path() {
        let all = |_| true;
        let find = |method: Method, path: &str| match find_route(&method, path, all) {
            Ok(route) => (200, Some(route.endpoint), route.parameter),
            Err(response) => (
                response.status().as_u16(),
                None,
                response
                    .headers()
                    .get(header::ALLOW)
                    .map(|value| value.to_str().unwrap().to_owned())
                    .unwrap_or_default(),
            ),
        };
        assert_eq!(
            find(Method::GET, "/api/v1/state/a%2Fb%20c"),
            (200, Some(Endpoint::State), "a/b c".to_owned())
        );
        assert_eq!(
            find(Method::HEAD, "/healthz"),
            (200, Some(Endpoint::Healthz), String::new())
        );
        assert_eq!(
            find(Method::POST, "/healthz"),
            (405, None, "GET,HEAD".to_owned())
        );
        assert_eq!(
            find(Method::GET, "/api/v1/actions/t"),
            (405, None, "POST".to_owned())
        );
        assert_eq!(find(Method::GET, "/nope"), (404, None, String::new()));
        assert_eq!(
            find(Method::GET, "/api/v1/state/%FF"),
            (400, None, String::new())
        );
        let public_only = |surface| surface == Surface::Public;
        assert_eq!(
            find_route(&Method::GET, "/api/v1/dlq", public_only)
                .err()
                .map(|response| response.status()),
            Some(StatusCode::NOT_FOUND)
        );
    }

    #[test]
    fn json_content_types_are_recognised() {
        for (value, expected) in [
            (Some("application/json"), true),
            (Some("application/json; charset=utf-8"), true),
            (Some("Application/JSON"), true),
            (Some("application/problem+json"), true),
            (Some("text/json"), false),
            (Some("application/x-www-form-urlencoded"), false),
            (None, false),
        ] {
            let mut headers = HeaderMap::new();
            if let Some(value) = value {
                headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(value));
            }
            assert_eq!(has_json_content_type(&headers), expected, "{value:?}");
        }
    }
}
