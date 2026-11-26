// Generated from public web strings by web/scripts/extract-code-blocks-fixture.mjs. Do not edit.
#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_tower_layers {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
fn build<S>(ranvier_adapter: S) {
use std::time::Duration;
use http::StatusCode;
use tower::ServiceBuilder;
use tower_http::{
    cors::CorsLayer,
    trace::TraceLayer,
    timeout::TimeoutLayer,
};

let service = ServiceBuilder::new()
    .layer(CorsLayer::permissive())
    .layer(TraceLayer::new_for_http())
    .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(30)))
    .service(ranvier_adapter);
let _ = service;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod integration_tower_auth {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
#[derive(Clone)]
struct Claims;
fn validate_jwt(_token: &str, _secret: &str) -> Result<Claims, ()> { Ok(Claims) }
fn build<S>(secret: String, ranvier_adapter: S) {
use std::future::{ready, Ready};
use http::{header, Request, Response, StatusCode};
use tower::ServiceBuilder;
use tower_http::auth::{AsyncAuthorizeRequest, AsyncRequireAuthorizationLayer};

#[derive(Clone)]
struct JwtAuthorizer { secret: String }

impl<B> AsyncAuthorizeRequest<B> for JwtAuthorizer {
    type RequestBody = B;
    type ResponseBody = String;
    type Future = Ready<Result<Request<B>, Response<String>>>;

    fn authorize(&mut self, mut request: Request<B>) -> Self::Future {
        let verified = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .and_then(|token| validate_jwt(token, &self.secret).ok());
        match verified {
            Some(auth_ctx) => {
                request.extensions_mut().insert(auth_ctx);
                ready(Ok(request))
            }
            None => {
                let mut response = Response::new("unauthorized".to_string());
                *response.status_mut() = StatusCode::UNAUTHORIZED;
                ready(Err(response))
            }
        }
    }
}

let service = ServiceBuilder::new()
    .layer(AsyncRequireAuthorizationLayer::new(JwtAuthorizer { secret }))
    .service(ranvier_adapter);
let _ = service;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod decision_cors {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
fn build<S>(ranvier_handler: S) {
use tower::ServiceBuilder;
use tower_http::cors::{CorsLayer, Any};

let app = ServiceBuilder::new()
    .layer(
        CorsLayer::new()
            .allow_origin(Any)
            .allow_methods(Any)
    )
    .service(ranvier_handler);
let _ = app;
}
}

#[rustfmt::skip] // Preserve the exact exported source for drift checking.
mod decision_tower_middleware {
#![allow(dead_code, unused_variables, unused_imports, unused_must_use, clippy::all)]
use ranvier_core::prelude::*;
use http::{Request, Response, StatusCode};
use ranvier_core::{Bus, Outcome};
use ranvier_macros::transition;
use ranvier_runtime::{Axon, ExecutionReport};
use std::convert::Infallible;
use tower::{Service, ServiceBuilder, service_fn};
use tower_http::validate_request::ValidateRequestHeaderLayer;

#[transition]
async fn business_logic(input: String) -> Outcome<String, String> {
    if input.trim().is_empty() {
        Outcome::Fault("Empty request".into())
    } else {
        Outcome::Next(input)
    }
}

fn reply(status: StatusCode, body: String) -> Response<String> {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    response.headers_mut().insert(http::header::CACHE_CONTROL, http::HeaderValue::from_static("no-store"));
    response.headers_mut().insert(http::header::CONTENT_TYPE, http::HeaderValue::from_static("text/plain; charset=utf-8"));
    if status == StatusCode::UNAUTHORIZED {
        response.headers_mut().insert(http::header::WWW_AUTHENTICATE, http::HeaderValue::from_static("Bearer"));
    }
    response
}

// Static bearer credential demonstration; not JWT verification or an HTTP server.
// Enable tower's util and tower-http's auth features. Supply the credential at startup.
fn build_bearer_app(configured_bearer: &str) -> Result<
    impl Service<Request<String>, Response = Response<String>, Error = Infallible> + Clone,
    &'static str,
> {
    if configured_bearer.is_empty() || configured_bearer.len() > 4096
        || !configured_bearer.is_ascii()
        || configured_bearer.bytes().any(|byte| byte.is_ascii_whitespace())
        || http::HeaderValue::from_str(&format!("Bearer {configured_bearer}")).is_err()
    {
        return Err("Invalid bearer configuration");
    }
    let axon = Axon::<String, String, String>::new("tower-business").then(business_logic);
    let credential = configured_bearer.to_owned();
    Ok(ServiceBuilder::new()
        .layer(ValidateRequestHeaderLayer::custom(move |request: &mut Request<String>| {
            let mut headers = request.headers().get_all(http::header::AUTHORIZATION).iter();
            let accepted = headers.next().and_then(|header| header.to_str().ok())
                .and_then(|header| header.split_once(' '))
                .is_some_and(|(scheme, token)| scheme.eq_ignore_ascii_case("Bearer") && token == credential);
            if !accepted || headers.next().is_some() {
                Err(reply(StatusCode::UNAUTHORIZED, "Unauthorized".into()))
            } else {
                Ok(())
            }
        }))
        .service(service_fn(move |request: Request<String>| {
            let axon = axon.clone();
            async move {
                let mut bus = Bus::new();
                let report = axon.execute(request.into_body(), &(), &mut bus).await;
                if report.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
                    return Ok(reply(StatusCode::SERVICE_UNAVAILABLE, "Reconciliation required".into()));
                }
                // This local example accepts only unpersisted execution.
                Ok::<_, Infallible>(match report {
                    ExecutionReport::Unpersisted { result: Outcome::Next(body), .. } => reply(StatusCode::OK, body),
                    ExecutionReport::Unpersisted { result: Outcome::Fault(_), .. } => reply(StatusCode::BAD_REQUEST, "Request rejected".into()),
                    ExecutionReport::Unpersisted { .. } => reply(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error".into()),
                    _ => reply(StatusCode::SERVICE_UNAVAILABLE, "Reconciliation required".into()),
                })
            }
        })))
}

// Complex case: Transition (visualized)
// Trusted ingress inserts this capability after credential verification.
// This example does not authenticate a client-supplied header itself.
#[derive(Clone)]
struct VerifiedPrincipal { subject: String, roles: Vec<String> }
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct AuthenticatedRequest { body: String, subject: String, roles: Vec<String> }
// Local authoritative snapshot for this example; revocation needs a production ledger.
struct AccessPolicy { active_subjects: std::collections::HashSet<String>, required_role: String }
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum AccessError { Unauthenticated, SubscriptionRequired, Forbidden }

#[transition(resources = AccessPolicy)]
async fn read_principal(input: String, bus: &mut Bus) -> Outcome<AuthenticatedRequest, AccessError> {
    match bus.read::<VerifiedPrincipal>() {
        Some(principal) if !principal.subject.trim().is_empty() => Outcome::Next(AuthenticatedRequest {
            body: input, subject: principal.subject.clone(), roles: principal.roles.clone(),
        }),
        _ => Outcome::Fault(AccessError::Unauthenticated),
    }
}
#[transition]
async fn check_subscription(input: AuthenticatedRequest, policy: &AccessPolicy) -> Outcome<AuthenticatedRequest, AccessError> {
    if !policy.active_subjects.contains(&input.subject) { return Outcome::Fault(AccessError::SubscriptionRequired); }
    Outcome::Next(input)
}
#[transition]
async fn require_role(input: AuthenticatedRequest, policy: &AccessPolicy) -> Outcome<AuthenticatedRequest, AccessError> {
    if policy.required_role.trim().is_empty() || !input.roles.iter().any(|role| role == &policy.required_role) {
        return Outcome::Fault(AccessError::Forbidden);
    }
    Outcome::Next(input)
}
#[transition(resources = AccessPolicy)]
async fn handle_request(input: AuthenticatedRequest) -> Outcome<String, AccessError> {
    Outcome::Next(input.body)
}
fn compose() {

let axon = Axon::<String, String, AccessError, AccessPolicy>::new("subscribed-request")
    .then(read_principal)
    .then(check_subscription)
    .then(require_role)
    .then(handle_request);
}
}
