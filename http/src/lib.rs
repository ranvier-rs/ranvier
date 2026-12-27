//! # ranvier-http - HTTP Ingress Adapter for Ranvier
//!
//! This crate provides the **Hyper 1.0 native boundary layer** for Ranvier.
//! It implements `Ranvier::http()` as an Ingress Circuit Builder (Discussion 193).
//!
//! ## What it does and what tower does
//!
//! This crate owns routes, typed JSON input and output, health endpoints,
//! SSE, cooperative time limits, and the two guards that put facts on the
//! Bus. Everything that only concerns HTTP is a tower layer or service of the
//! application's choice: see [`HttpIngress::layer`] and
//! [`HttpIngress::fallback_service`].
//!
//! ## Key Components
//!
//! - `Ranvier::http()` - Entry point for building HTTP ingress
//! - `HttpIngress` - Builder for configuring routes and server
//! - `RanvierService` - Hyper Service adapter for Axon execution
//!
//! ## Example
//!
//! ```rust,ignore
//! use ranvier_core::prelude::*;
//! use ranvier_http::prelude::*;
//!
//! let hello = Axon::new("Hello")
//!     .then(|_| async { "Hello, Ranvier!" });
//!
//! Ranvier::http()
//!     .bind("127.0.0.1:3000")
//!     .route("/", hello)
//!     .run()
//!     .await?;
//! ```

pub mod bus_ext;
pub mod contract;
pub mod extract;
pub mod guard;
pub mod ingress;
mod layer;
pub mod response;
pub mod service;
pub mod sse;

pub mod test_harness;

pub use bus_ext::{BusHttpExt, json_outcome};
pub use contract::{ContentContract, ResponseContract, RouteContract, RouteSpec, TypeSchema};
pub use extract::{
    CookieJar, DEFAULT_BODY_LIMIT, ExtractError, FromRequest, Header, Json, Path, Query,
};
#[cfg(feature = "validation")]
pub use extract::{ValidatedJson, ValidationErrorBody};
pub use guard::{
    AuthGuard, AuthStrategy, AuthorizationHeader, BusInjectorFn, GuardExec, GuardIntegration,
    GuardRejection, IdempotencyCache, IdempotencyCacheStats, IdempotencyCachedResponse,
    IdempotencyGuard, IdempotencyKey, RegisteredGuard, ResponseBodyTransformFn,
    ResponseExtractorFn, register_guard,
};
#[cfg(feature = "streaming")]
pub use ingress::RetainedStream;
pub use ingress::{
    HttpGuardDescriptor, HttpGuardScope, HttpIngress, HttpRouteDescriptor, HttpTaskDrainReport,
    PathParams, PeerAddr, QueryParams, Ranvier, RawIngressService, RequestId, RouteGroup,
};
pub use layer::{Body, BoxError, Route};
pub use response::{
    ErrorBody, ErrorMessage, Html, HttpResponse, IntoProblemDetail, IntoResponse, ProblemDetail,
    json_error_response, outcome_to_json_problem_response, outcome_to_json_response,
    outcome_to_problem_response, outcome_to_response, outcome_to_response_with_error,
};
pub use service::RanvierService;
pub use sse::{Sse, SseEvent, from_event_source, from_event_source_cancellable};
pub use test_harness::{TestApp, TestHarnessError, TestRequest, TestResponse};

/// Collects Guard registrations for per-route Guard configuration.
///
/// Returns a `Vec<RegisteredGuard>` for use with `post_with_guards()`,
/// `get_with_guards()`, and other per-route Guard methods.
///
/// # Example
///
/// ```rust,ignore
/// use ranvier_http::guards;
/// use ranvier_http::guard::{AuthGuard, IdempotencyGuard};
///
/// Ranvier::http()
///     .guard(AuthGuard::<()>::custom(verify_jwt))  // global guard
///     .post_with_guards("/api/orders", order_circuit, guards![
///         IdempotencyGuard::<()>::ttl_5min(),
///     ])
///     .get("/api/orders", list_circuit)  // no extra guards
/// ```
#[macro_export]
macro_rules! guards {
    [$($guard:expr),* $(,)?] => {
        vec![$( $crate::register_guard($guard) ),*]
    };
}

/// Prelude module for convenient imports
pub mod prelude {
    pub use crate::bus_ext::{BusHttpExt, json_outcome};
    pub use crate::contract::RouteSpec;
    pub use crate::extract::{
        CookieJar, DEFAULT_BODY_LIMIT, ExtractError, FromRequest, Header, Json, Path, Query,
    };
    #[cfg(feature = "validation")]
    pub use crate::extract::{ValidatedJson, ValidationErrorBody};
    pub use crate::guard::{
        AuthGuard, AuthStrategy, AuthorizationHeader, BusInjectorFn, GuardExec, GuardIntegration,
        GuardRejection, IdempotencyCache, IdempotencyCacheStats, IdempotencyCachedResponse,
        IdempotencyGuard, IdempotencyKey, RegisteredGuard, ResponseBodyTransformFn,
        ResponseExtractorFn, register_guard,
    };
    #[cfg(feature = "streaming")]
    pub use crate::ingress::RetainedStream;
    pub use crate::ingress::{
        HttpGuardDescriptor, HttpGuardScope, HttpIngress, HttpRouteDescriptor, HttpTaskDrainReport,
        PathParams, PeerAddr, QueryParams, Ranvier, RawIngressService, RequestId, RouteGroup,
    };
    pub use crate::response::{
        ErrorBody, ErrorMessage, Html, HttpResponse, IntoProblemDetail, IntoResponse,
        ProblemDetail, json_error_response, outcome_to_json_problem_response,
        outcome_to_json_response, outcome_to_problem_response, outcome_to_response,
        outcome_to_response_with_error,
    };
    pub use crate::service::RanvierService;
    pub use crate::sse::{Sse, SseEvent, from_event_source, from_event_source_cancellable};
    pub use crate::test_harness::{TestApp, TestHarnessError, TestRequest, TestResponse};
}
