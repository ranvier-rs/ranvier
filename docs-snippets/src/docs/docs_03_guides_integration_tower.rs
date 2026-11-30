// Generated from docs/03_guides/integration_tower.md (path in the ranvier-workspace checkout) by scripts/docs-snippets.mjs. Do not edit.

// docs/03_guides/integration_tower.md block 01
#[rustfmt::skip]
mod b01 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use http::StatusCode;
use std::time::Duration;
fn build<S>(ranvier_adapter: S) {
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
    .service(ranvier_adapter);  // ← Ranvier handler
}
}

// docs/03_guides/integration_tower.md block 02
#[rustfmt::skip]
mod b02 {
#![allow(dead_code, unused_variables, unused_imports, unused_mut, unused_assignments, unreachable_code, non_snake_case, non_camel_case_types, deprecated, clippy::all)]
use http::{Request, Response};
use ranvier::AuthContext;
use std::future::{ready, Ready};
use tower::ServiceBuilder;
fn validate_jwt<B>(request: &Request<B>, secret: &str) -> Result<AuthContext, String> { todo!() }
fn unauthorized() -> Response<String> { todo!() }
fn build<S>(ranvier_adapter: S, secret: String) {
use tower_http::auth::{AsyncAuthorizeRequest, AsyncRequireAuthorizationLayer};

// validate_jwt() and unauthorized() are your application's helpers.

#[derive(Clone)]
struct JwtAuthorizer { secret: String }

impl<B> AsyncAuthorizeRequest<B> for JwtAuthorizer {
    type RequestBody = B;
    type ResponseBody = String;
    type Future = Ready<Result<Request<B>, Response<String>>>;

    fn authorize(&mut self, mut request: Request<B>) -> Self::Future {
        // JWT validation logic...
        let auth_ctx = match validate_jwt(&request, &self.secret) {
            Ok(ctx) => ctx,
            Err(_) => return ready(Err(unauthorized())),
        };
        request.extensions_mut().insert(auth_ctx);
        ready(Ok(request))
    }
}

let service = ServiceBuilder::new()
    .layer(AsyncRequireAuthorizationLayer::new(JwtAuthorizer { secret }))
    .service(ranvier_adapter);
}
}
