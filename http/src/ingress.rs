//! # Ingress Module - Flat API Entry Point
//!
//! Implements Discussion 193: `Ranvier::http()` is an **Ingress Circuit Builder**, not a web server.
//!
//! ## API Surface (MVP)
//!
//! - `bind(addr)` — Execution unit
//! - `route(path, circuit)` — Core wiring
//! - `fallback(circuit)` — Circuit completeness
//! - `into_raw_service()` — Escape hatch to Raw API
//!
//! ## Flat API Principle (Discussion 192)
//!
//! User code depth ≤ 2. Complexity is isolated, not hidden.

use bytes::Bytes;
use http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use ranvier_core::prelude::*;
use ranvier_runtime::{Axon, ExecutionTerminal};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tracing::Instrument;

use crate::contract::{ContentContract, InputDecoder, RouteContract, RouteSpec, TypeSchema};
use crate::guard::{
    GuardExec, GuardIntegration, IdempotencyCachedResponse, RegisteredGuard,
    ResponseBodyTransformFn, ResponseExtractorFn, register_guard,
};
use crate::layer::{Body, BoxError, LayerFn, Route, RouteFuture, erase_layer};
use crate::response::{
    HttpResponse, IntoResponse, boxed_body, build_response, json_error_response,
    outcome_to_json_response, outcome_to_response, outcome_to_response_with_error,
};

/// The Ranvier Framework entry point.
///
/// `Ranvier` provides static methods to create Ingress builders for various protocols.
/// Currently only HTTP is supported.
pub struct Ranvier;

impl Ranvier {
    /// Create an HTTP Ingress Circuit Builder.
    pub fn http<R>() -> HttpIngress<R>
    where
        R: Clone + Send + Sync + 'static,
    {
        HttpIngress::new()
    }
}

/// What every route handler of one application shares.
struct AppContext<R> {
    resources: Arc<R>,
    /// Injectors from [`HttpIngress::bus_from_extension`]: they run on every
    /// route, wherever they were registered.
    extension_injectors: Vec<BusInjector>,
}

/// Route handler type: boxed async function returning Response
type RouteHandler<R> = Arc<
    dyn Fn(
            http::request::Parts,
            Body,
            Arc<AppContext<R>>,
        ) -> Pin<Box<dyn Future<Output = HttpResponse> + Send>>
        + Send
        + Sync,
>;

/// The identifier of the current request, on the Bus of every route.
///
/// It is the `x-request-id` request header when there is one (for example set
/// by `tower_http::request_id::SetRequestIdLayer`), otherwise a new UUID. The
/// request span carries the same value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct RequestId(pub String);

impl RequestId {
    fn of(parts: &http::request::Parts) -> Self {
        let header = parts.headers.get(REQUEST_ID_HEADER);
        Self(
            header
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
        )
    }
}

/// The other end of the connection, as a request extension.
///
/// Set by the server that [`HttpIngress::run`] and its variants start; a layer
/// reads it from the request and [`HttpIngress::bus_from_extension`] brings it
/// to the Bus. An embedding server inserts it itself. Behind a proxy this is
/// the address of the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerAddr(pub SocketAddr);

#[derive(Clone)]
struct RequestCancellationToken(CancellationToken);

#[cfg(feature = "streaming")]
#[derive(Clone)]
struct RequestTaskOwner(ManagedTaskRegistry);

const DEFAULT_MANAGED_TASK_CAPACITY: usize = 1024;

#[derive(Clone)]
struct ManagedTaskRegistry {
    tasks: Arc<Mutex<tokio::task::JoinSet<()>>>,
    closed: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(feature = "streaming")]
    reservation_limit: usize,
    /// Owns every SSE stream's prefix, producer and cleanup, and keeps
    /// streams that need recovery review until they are released.
    #[cfg(feature = "streaming")]
    streams: Arc<ranvier_runtime::streaming_supervisor::StreamSupervisor>,
    #[cfg(feature = "streaming")]
    on_stream_retained: Option<StreamRetainedHook>,
}

/// A supervised SSE stream that finished but is held for recovery review.
///
/// The stream's compensation did not finish, or a durability write was not
/// acknowledged. Its custody slot stays taken until
/// `report.release_settled_until` succeeds. Nothing is replayed
/// automatically, and the hold ends with the process: after a restart, use
/// the trace store and the reconciliation runbook.
#[cfg(feature = "streaming")]
#[derive(Clone)]
pub struct RetainedStream {
    /// Route method.
    pub method: Method,
    /// Route path pattern.
    pub path: String,
    /// Recovery operations for the held stream.
    pub report: ranvier_runtime::streaming_report_handle::StreamRecoveryHandle,
}

#[cfg(feature = "streaming")]
type StreamRetainedHook = Arc<dyn Fn(RetainedStream) + Send + Sync>;

impl ManagedTaskRegistry {
    #[cfg_attr(not(feature = "streaming"), allow(unused_variables))]
    fn with_limit(reservation_limit: usize) -> Self {
        Self {
            tasks: Arc::new(Mutex::new(tokio::task::JoinSet::new())),
            closed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(feature = "streaming")]
            reservation_limit,
            #[cfg(feature = "streaming")]
            streams: Arc::new(
                ranvier_runtime::streaming_supervisor::StreamSupervisor::new(reservation_limit),
            ),
            #[cfg(feature = "streaming")]
            on_stream_retained: None,
        }
    }
}

#[cfg(feature = "streaming")]
impl ManagedTaskRegistry {
    /// Admit one slot before request callbacks. Known closed admission does not
    /// queue behind a pending drain; closure while waiting is rechecked.
    async fn reserve(&self) -> Result<ManagedTaskReservation, TaskReservationError> {
        if self.is_closed() {
            return Err(TaskReservationError::Closed);
        }
        let mut tasks = self.tasks.lock().await;
        if self.is_closed() {
            return Err(TaskReservationError::Closed);
        }
        // Reap completed work so admission counts live slots, not historical requests.
        while let Some(result) = tasks.try_join_next() {
            if result.is_err() {
                tracing::warn!("Managed task completed abnormally during admission");
            }
        }
        if tasks.len() >= self.reservation_limit {
            return Err(TaskReservationError::Capacity);
        }
        let (sender, receiver) = tokio::sync::oneshot::channel::<ManagedTask>();
        tasks.spawn(async move {
            if let Ok(task) = receiver.await {
                task.await;
            }
        });
        Ok(ManagedTaskReservation(sender))
    }

    fn is_closed(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn with_stream_retained(mut self, hook: Option<StreamRetainedHook>) -> Self {
        self.on_stream_retained = hook;
        self
    }
}

impl Default for ManagedTaskRegistry {
    fn default() -> Self {
        Self::with_limit(DEFAULT_MANAGED_TASK_CAPACITY)
    }
}

#[cfg(feature = "streaming")]
#[derive(Debug, PartialEq, Eq)]
enum TaskReservationError {
    Closed,
    Capacity,
}

#[cfg(feature = "streaming")]
type ManagedTask = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// An admitted slot, counted by drain before request callbacks execute.
#[cfg(feature = "streaming")]
struct ManagedTaskReservation(tokio::sync::oneshot::Sender<ManagedTask>);

#[cfg(feature = "streaming")]
impl ManagedTaskReservation {
    fn start<F>(self, future: F) -> Result<(), ManagedTask>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.0.send(Box::pin(future))
    }
}

/// Result of draining HTTP adapter-owned SSE tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HttpTaskDrainReport {
    /// Tasks that exceeded the drain deadline and were explicitly aborted.
    pub forced_aborts: usize,
    /// SSE streams that finished but are still held for recovery review
    /// (unfinished compensation or unconfirmed durability). They stay in
    /// memory only; after the process exits, use the trace store.
    pub streams_retained: usize,
    /// SSE streams whose frame had not finished by the drain deadline.
    pub streams_unsettled: usize,
}

impl ManagedTaskRegistry {
    async fn drain_until(&self, deadline: tokio::time::Instant) -> HttpTaskDrainReport {
        let forced_aborts = self.drain_tasks_until(deadline).await;
        let (streams_retained, streams_unsettled) = self.drain_streams_until(deadline).await;
        HttpTaskDrainReport {
            forced_aborts,
            streams_retained,
            streams_unsettled,
        }
    }

    /// Close stream admission, wait for running frames to the same deadline
    /// and count what is still held. Nothing is detached or aborted here.
    #[cfg(feature = "streaming")]
    async fn drain_streams_until(&self, deadline: tokio::time::Instant) -> (usize, usize) {
        use ranvier_runtime::streaming_supervisor::StreamDrainStatus;
        let Ok(mut lease) = self.streams.close_for_drain() else {
            tracing::warn!("SSE stream custody unavailable during drain");
            return (0, 0);
        };
        lease.settle_until(deadline).await;
        let mut retained = 0;
        let mut unsettled = lease.unfinalized_reservations();
        for (_, status) in lease.statuses() {
            match status {
                StreamDrainStatus::Settled | StreamDrainStatus::ReportAlreadyTransferred => {
                    retained += 1
                }
                _ => unsettled += 1,
            }
        }
        if retained + unsettled > 0 {
            tracing::warn!(
                streams_retained = retained,
                streams_unsettled = unsettled,
                "SSE streams still held for recovery review at shutdown"
            );
        }
        (retained, unsettled)
    }

    #[cfg(not(feature = "streaming"))]
    async fn drain_streams_until(&self, _deadline: tokio::time::Instant) -> (usize, usize) {
        (0, 0)
    }

    async fn drain_tasks_until(&self, deadline: tokio::time::Instant) -> usize {
        let mut tasks = self.tasks.lock().await;
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        loop {
            if tasks.is_empty() {
                return 0;
            }
            match tokio::time::timeout_at(deadline, tasks.join_next()).await {
                Ok(Some(Ok(()))) => {}
                Ok(Some(Err(error))) => {
                    tracing::warn!(error = %error, "HTTP child task join failed");
                }
                Ok(None) => return 0,
                Err(_) => {
                    let forced_aborts = tasks.len();
                    tasks.abort_all();
                    while let Some(result) = tasks.join_next().await {
                        if let Err(error) = result
                            && !error.is_cancelled()
                        {
                            tracing::warn!(error = %error, "HTTP child task abort join failed");
                        }
                    }
                    return forced_aborts;
                }
            }
        }
    }
}

#[cfg(feature = "streaming")]
fn task_admission_closed_response(reconciliation_required: bool) -> HttpResponse {
    build_response(
        Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header("content-type", "application/json")
            .header("cache-control", "no-store"),
        boxed_body(
            serde_json::json!({
                "error": "Managed task admission is closed",
                "code": "managed_task_admission_closed",
                "reconciliation_required": reconciliation_required,
            })
            .to_string(),
        ),
    )
}

/// SSE stream custody is full, usually because finished streams are held
/// for recovery review. Refused before any request callback.
#[cfg(feature = "streaming")]
fn stream_capacity_response() -> HttpResponse {
    build_response(
        Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header("content-type", "application/json")
            .header("cache-control", "no-store"),
        boxed_body(
            serde_json::json!({"code": "stream_recovery_capacity_exhausted", "reconciliation_required": false})
                .to_string(),
        ),
    )
}

/// Cleanup budget for a supervised SSE stream's Saga compensation.
#[cfg(feature = "streaming")]
const SSE_CLEANUP_GRACE: Duration = Duration::from_secs(30);

/// Final SSE frame from the joined report. `[DONE]` only for a normal source
/// end whose cleanup is not incomplete and whose end record is not unconfirmed.
#[cfg(feature = "streaming")]
fn sse_terminal_frame<Out: Send + 'static, E: Send + 'static>(
    report: &ranvier_runtime::streaming_report_handle::StreamReportHandle<Out, E>,
) -> &'static str {
    use ranvier_runtime::streaming_report_handle::{
        StreamCleanupAssessment, StreamConsumptionAssessment,
    };
    if matches!(
        report.stream_end_durability(),
        Ok(Some(ranvier_runtime::StreamDurability::Unconfirmed { .. }))
    ) {
        tracing::error!(
            failure_source = "stream_durability",
            "Stream end record was not acknowledged"
        );
        return "event: error\ndata: {\"code\":\"stream_durability_unconfirmed\",\"reconciliation_required\":true}\n\n";
    }
    let Ok(Some(assessment)) = report.assessment() else {
        return "event: error\ndata: {\"code\":\"stream_settlement_timeout\",\"reconciliation_required\":true}\n\n";
    };
    match assessment.consumption {
        Some(StreamConsumptionAssessment::Completed) => {
            if assessment.cleanup == StreamCleanupAssessment::Incomplete {
                "event: error\ndata: {\"code\":\"stream_cleanup_incomplete\",\"reconciliation_required\":true}\n\n"
            } else {
                "data: [DONE]\n\n"
            }
        }
        Some(StreamConsumptionAssessment::Cancelled)
        | Some(StreamConsumptionAssessment::SupervisorCancelled) => {
            "event: error\ndata: {\"code\":\"stream_cancelled\"}\n\n"
        }
        Some(StreamConsumptionAssessment::TimedOut) => {
            "event: error\ndata: {\"code\":\"stream_timeout\"}\n\n"
        }
        _ => "event: error\ndata: {\"code\":\"stream_terminal_invalid\"}\n\n",
    }
}

/// Release a settled stream's custody, or hand it to the retained-stream
/// callback (or log it) for recovery review.
#[cfg(feature = "streaming")]
async fn settle_stream_custody<Out: Send + 'static, E: Send + 'static>(
    report: &ranvier_runtime::streaming_report_handle::StreamReportHandle<Out, E>,
    (method, path, hook): &(Method, String, Option<StreamRetainedHook>),
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let Err(error) = report.release_settled_until(deadline).await else {
        return;
    };
    match hook {
        Some(hook) => hook(RetainedStream {
            method: method.clone(),
            path: path.clone(),
            report: report.recovery_handle(),
        }),
        None => tracing::warn!(
            ?error,
            http.method = %method,
            http.path = %path,
            "SSE stream retained for recovery review"
        ),
    }
}

#[cfg(feature = "streaming")]
fn task_capacity_response() -> HttpResponse {
    build_response(
        Response::builder().status(StatusCode::SERVICE_UNAVAILABLE)
            .header("content-type", "application/json").header("cache-control", "no-store"),
        boxed_body(serde_json::json!({"code":"managed_task_capacity_exhausted", "reconciliation_required":false}).to_string()),
    )
}

fn install_request_cancellation(parts: &http::request::Parts, bus: &mut Bus) {
    if let Some(token) = parts.extensions.get::<RequestCancellationToken>() {
        bus.set_cancellation_token(token.0.clone());
    }
}

#[cfg(feature = "streaming")]
fn request_task_owner(parts: &http::request::Parts) -> Option<ManagedTaskRegistry> {
    parts
        .extensions
        .get::<RequestTaskOwner>()
        .map(|owner| owner.0.clone())
}

#[cfg(feature = "streaming")]
fn stream_reconciliation_response(status: StatusCode, payload: serde_json::Value) -> HttpResponse {
    build_response(
        Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .header("cache-control", "no-store"),
        boxed_body(payload.to_string()),
    )
}

async fn execute_http_axon<In, Out, E, R>(
    circuit: &Axon<In, Out, E, R>,
    input: In,
    resources: &R,
    bus: &mut Bus,
) -> Result<Outcome<Out, E>, HttpResponse>
where
    In: Send + Sync + Serialize + DeserializeOwned + 'static,
    Out: Send + Sync + Serialize + DeserializeOwned + 'static,
    E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
    R: Send + Sync + 'static,
{
    let execution_token = bus.cancellation_token().cloned().unwrap_or_default();
    let report = circuit
        .execute_cancellable(input, resources, bus, execution_token)
        .await;
    if let Some((status, payload)) = crate::response::durability_rejection(&report) {
        return Err(build_response(
            Response::builder()
                .status(status)
                .header("content-type", "application/json"),
            boxed_body(payload.to_string()),
        ));
    }
    let terminal = match report {
        ranvier_runtime::ExecutionReport::Unpersisted { result, .. }
        | ranvier_runtime::ExecutionReport::NotRequested { result, .. }
        | ranvier_runtime::ExecutionReport::Recorded { result, .. } => result,
        _ => {
            return Err(json_error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Execution durability requires reconciliation",
            ));
        }
    };
    match terminal {
        ExecutionTerminal::Outcome(outcome) => {
            // Answer reserved events before typed/fallback route mappers
            // can turn control outcomes into successful or unrelated statuses.
            if let Outcome::Emit(event, _) = &outcome {
                if let Some(response) = crate::service::reserved_event_response(event) {
                    return Err(response.map(BodyExt::boxed));
                }
            }
            Ok(outcome)
        }
        ExecutionTerminal::Cancelled(context) => Err(cancellation_http_response(&context)),
    }
}

fn cancellation_status_message(context: &CancellationContext) -> (StatusCode, &'static str) {
    match context.reason {
        CancellationReason::DeadlineExceeded => (
            StatusCode::REQUEST_TIMEOUT,
            "Request timeout: pipeline deadline exceeded",
        ),
        CancellationReason::OperatorShutdown => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Server shutdown interrupted request execution",
        ),
        CancellationReason::ClientDisconnected => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Request client disconnected",
        ),
        CancellationReason::Explicit => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Request execution cancelled",
        ),
    }
}
fn cancellation_http_response(context: &CancellationContext) -> HttpResponse {
    let (status, message) = cancellation_status_message(context);
    json_error_response(status, message)
}

fn parse_json_body<T>(body_bytes: &[u8]) -> Result<T, HttpResponse>
where
    T: DeserializeOwned,
{
    serde_json::from_slice(body_bytes).map_err(|error| {
        json_error_response(
            StatusCode::BAD_REQUEST,
            format!("Invalid request body: {error}"),
        )
    })
}

/// Read a request body. A length limit set by a layer answers `413`.
async fn read_body(body: Body) -> Result<Bytes, HttpResponse> {
    let error: BoxError = match body.collect().await {
        Ok(collected) => return Ok(collected.to_bytes()),
        Err(error) => error,
    };
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error.as_ref());
    while let Some(current) = cause {
        if current.is::<http_body_util::LengthLimitError>() {
            return Err(json_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request body is too large",
            ));
        }
        cause = current.source();
    }
    Err(json_error_response(
        StatusCode::BAD_REQUEST,
        "Failed to read request body",
    ))
}

fn skip_request_validation<T>(_input: &T) -> Result<(), HttpResponse> {
    Ok(())
}

#[cfg(feature = "validation")]
fn extract_error_to_http_response(error: crate::extract::ExtractError) -> HttpResponse {
    error
        .into_http_response()
        .map(|body| body.map_err(|never| match never {}).boxed())
}

#[cfg(feature = "validation")]
fn validate_json_body<T>(input: &T) -> Result<(), HttpResponse>
where
    T: validator::Validate,
{
    crate::extract::validate_payload(input).map_err(extract_error_to_http_response)
}

/// What runs around the Axon of a route. Each route takes a copy when it is
/// registered, so later registrations do not change it.
#[derive(Clone, Default)]
struct RouteScope {
    bus_injectors: Vec<BusInjector>,
    guards: Vec<Arc<dyn GuardExec>>,
    guard_descriptors: Vec<HttpGuardDescriptor>,
    response_extractors: Vec<ResponseExtractorFn>,
    body_transforms: Vec<ResponseBodyTransformFn>,
    /// Declared by the [`RouteSpec`] of the route.
    inputs: Vec<InputDecoder>,
}

impl RouteScope {
    fn add_guard(
        &mut self,
        registration: RegisteredGuard,
        describe: impl FnOnce(String) -> HttpGuardDescriptor,
    ) {
        let mut descriptor = describe(registration.label);
        descriptor.security_scheme_hint = registration.security_scheme_hint;
        self.guard_descriptors.push(descriptor);
        self.bus_injectors.extend(registration.bus_injectors);
        self.guards.push(registration.exec);
        self.response_extractors
            .extend(registration.response_extractor);
        self.body_transforms
            .extend(registration.response_body_transform);
    }

    /// Build the Bus of one request, run the guards and decode the declared
    /// inputs.
    ///
    /// The `Err` response is final: a rejection, the replay of an idempotent
    /// request, or an input that does not fit.
    async fn enter<R>(
        &self,
        parts: &http::request::Parts,
        request_id: RequestId,
        app: &AppContext<R>,
    ) -> Result<Bus, HttpResponse> {
        let mut bus = Bus::new();
        install_request_cancellation(parts, &mut bus);
        bus.insert_shared(request_id);
        inject_query_params(parts, &mut bus);
        if let Some(params) = parts.extensions.get::<PathParams>() {
            bus.insert_shared(params.clone());
        }
        for injector in app.extension_injectors.iter().chain(&self.bus_injectors) {
            injector(parts, &mut bus);
        }
        for guard in &self.guards {
            if let Err(rejection) = guard.exec_guard(&mut bus).await {
                let response = json_error_response(rejection.status, &rejection.message);
                return Err(self.decorate(&bus, response));
            }
        }
        if let Some(cached) = bus.read::<IdempotencyCachedResponse>() {
            let mut response = build_response(
                Response::builder().status(cached.status),
                boxed_body(cached.body.clone()),
            );
            if let Some(content_type) = &cached.content_type {
                response
                    .headers_mut()
                    .insert(http::header::CONTENT_TYPE, content_type.clone());
            }
            return Err(self.decorate(&bus, response));
        }
        for decode in &self.inputs {
            if let Err(response) = decode(parts, &mut bus) {
                return Err(self.decorate(&bus, response));
            }
        }
        Ok(bus)
    }

    /// Let the guards write their response headers.
    fn decorate(&self, bus: &Bus, mut response: HttpResponse) -> HttpResponse {
        for extractor in &self.response_extractors {
            extractor(bus, response.headers_mut());
        }
        response
    }

    /// [`decorate`](Self::decorate), then hand the body to the guards that
    /// asked for it. Without such a guard the body is not collected.
    async fn finish(&self, bus: &Bus, response: HttpResponse) -> HttpResponse {
        let response = self.decorate(bus, response);
        if self.body_transforms.is_empty() {
            return response;
        }
        let (parts, body) = response.into_parts();
        let mut content = match body.collect().await {
            Ok(collected) => collected.to_bytes(),
            Err(never) => match never {},
        };
        for transform in &self.body_transforms {
            content = transform(bus, &parts, content);
        }
        Response::from_parts(parts, boxed_body(content))
    }
}

/// Build the handler of one route: guards, body, Axon, response.
///
/// The body is read after the guards accepted the request.
fn axon_handler<In, Out, E, R, D, W>(
    scope: RouteScope,
    label: (String, String),
    circuit: Axon<In, Out, E, R>,
    needs_body: bool,
    decode: D,
    respond: W,
) -> RouteHandler<R>
where
    In: Send + Sync + Serialize + DeserializeOwned + 'static,
    Out: Send + Sync + Serialize + DeserializeOwned + 'static,
    E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
    R: Send + Sync + 'static,
    D: Fn(&[u8]) -> Result<In, HttpResponse> + Send + Sync + 'static,
    W: Fn(Outcome<Out, E>) -> HttpResponse + Send + Sync + 'static,
{
    let route = Arc::new((scope, circuit, decode, respond));
    let (method, path) = label;
    Arc::new(move |parts, body, app| {
        let route = route.clone();
        let request_id = RequestId::of(&parts);
        let span = tracing::info_span!(
            "HTTPRequest",
            ranvier.http.method = %method,
            ranvier.http.path = %path,
            ranvier.http.request_id = %request_id.0
        );
        Box::pin(
            async move {
                let (scope, circuit, decode, respond) = &*route;
                let mut bus = match scope.enter(&parts, request_id, &app).await {
                    Ok(bus) => bus,
                    Err(response) => return response,
                };
                let content = if needs_body {
                    read_body(body).await
                } else {
                    Ok(Bytes::new())
                };
                let input = match content.and_then(|content| decode(&content)) {
                    Ok(input) => input,
                    Err(response) => return scope.decorate(&bus, response),
                };
                match execute_http_axon(circuit, input, &*app.resources, &mut bus).await {
                    Ok(outcome) => scope.finish(&bus, respond(outcome)).await,
                    Err(response) => scope.decorate(&bus, response),
                }
            }
            .instrument(span),
        )
    })
}

type LifecycleHook = Arc<dyn Fn() + Send + Sync>;
type BusInjector = Arc<dyn Fn(&http::request::Parts, &mut Bus) + Send + Sync + 'static>;
type HealthCheckFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
type HealthCheckFn<R> = Arc<dyn Fn(Arc<R>) -> HealthCheckFuture + Send + Sync>;
const REQUEST_ID_HEADER: &str = "x-request-id";

fn should_suppress_incomplete_message_error() -> bool {
    matches!(
        std::env::var("RANVIER_SUPPRESS_INCOMPLETE_MESSAGE_ERROR"),
        Ok(value) if matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES")
    )
}

#[derive(Clone)]
struct NamedHealthCheck<R> {
    name: String,
    check: HealthCheckFn<R>,
}

#[derive(Clone)]
struct HealthConfig<R> {
    health_path: Option<String>,
    readiness_path: Option<String>,
    liveness_path: Option<String>,
    checks: Vec<NamedHealthCheck<R>>,
}

impl<R> Default for HealthConfig<R> {
    fn default() -> Self {
        Self {
            health_path: None,
            readiness_path: None,
            liveness_path: None,
            checks: Vec::new(),
        }
    }
}

/// TLS configuration for HTTPS serving.
#[cfg(feature = "tls")]
#[derive(Clone)]
struct TlsAcceptorConfig {
    cert_path: String,
    key_path: String,
}

#[derive(Serialize)]
struct HealthReport {
    status: &'static str,
    probe: &'static str,
    checks: Vec<HealthCheckReport>,
}

#[derive(Serialize)]
struct HealthCheckReport {
    name: String,
    status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// The values of the `:name` and `*name` segments of the matched route.
///
/// [`get`](Self::get) is for values such as ids: it decodes a segment, but
/// leaves it as it arrived when decoding would yield a path separator, a NUL
/// or a dot segment. `a%2Fb` and `a%252Fb` therefore both read `a%2Fb`. Where
/// such values are valid, use [`decoded`](Self::decoded) or
/// [`raw`](Self::raw), which keep them apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathParams {
    values: HashMap<String, String>,
    /// The values as they arrived, for those that differ from `values`.
    raw: HashMap<String, String>,
}

/// Public route descriptor snapshot for tooling integrations (e.g., OpenAPI generation).
#[derive(Clone, Debug)]
pub struct HttpRouteDescriptor {
    method: Method,
    path_pattern: String,
    guards: Vec<HttpGuardDescriptor>,
    contract: RouteContract,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum HttpGuardScope {
    Global,
    Group,
    Route,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HttpGuardDescriptor {
    name: String,
    scope: HttpGuardScope,
    scope_path: Option<String>,
    security_scheme_hint: Option<String>,
}

impl HttpGuardDescriptor {
    pub fn global(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scope: HttpGuardScope::Global,
            scope_path: None,
            security_scheme_hint: None,
        }
    }

    pub fn group(name: impl Into<String>, prefix: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scope: HttpGuardScope::Group,
            scope_path: Some(prefix.into()),
            security_scheme_hint: None,
        }
    }

    pub fn route(name: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            scope: HttpGuardScope::Route,
            scope_path: Some(path.into()),
            security_scheme_hint: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn scope(&self) -> &HttpGuardScope {
        &self.scope
    }

    pub fn scope_path(&self) -> Option<&str> {
        self.scope_path.as_deref()
    }

    pub fn security_scheme_hint(&self) -> Option<&str> {
        self.security_scheme_hint.as_deref()
    }

    pub fn with_security_scheme_hint(mut self, security_scheme_hint: impl Into<String>) -> Self {
        self.security_scheme_hint = Some(security_scheme_hint.into());
        self
    }
}

impl HttpRouteDescriptor {
    pub fn new(method: Method, path_pattern: impl Into<String>) -> Self {
        Self {
            method,
            path_pattern: path_pattern.into(),
            guards: Vec::new(),
            contract: RouteContract::default(),
        }
    }

    pub fn method(&self) -> &Method {
        &self.method
    }

    pub fn path_pattern(&self) -> &str {
        &self.path_pattern
    }

    /// Returns the effective guard stack for this route in execution order.
    pub fn guard_descriptors(&self) -> &[HttpGuardDescriptor] {
        &self.guards
    }

    /// Returns a copy of this descriptor with the provided guard metadata.
    pub fn with_guard_descriptors(mut self, guards: Vec<HttpGuardDescriptor>) -> Self {
        self.guards = guards;
        self
    }

    /// What the route promises to its clients.
    pub fn contract(&self) -> &RouteContract {
        &self.contract
    }

    /// Returns a copy of this descriptor with the provided contract.
    pub fn with_contract(mut self, contract: RouteContract) -> Self {
        self.contract = contract;
        self
    }

    /// Returns the JSON Schema for the request body, if available.
    ///
    /// Known for routes registered with a typed body (`post_typed`,
    /// `post_typed_json_out` and the like).
    pub fn body_schema(&self) -> Option<&serde_json::Value> {
        let body = self.contract.request.as_ref()?;
        Some(&body.schema.as_ref()?.schema)
    }
}

/// Parsed query string parameters extracted from the request URI.
///
/// Automatically injected into the Bus by `HttpIngress` for every request.
/// Use `bus.read::<QueryParams>()` inside transitions to access query parameters.
///
/// # Example
///
/// ```rust,ignore
/// let page = bus.read::<QueryParams>()
///     .and_then(|q| q.get_parsed::<i64>("page"))
///     .unwrap_or(1);
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryParams {
    values: HashMap<String, String>,
}

impl QueryParams {
    /// Create QueryParams from a raw query string (e.g. `"page=1&limit=20"`).
    ///
    /// Keys and values are percent-decoded and `+` is a space. When a key
    /// repeats, its last value counts.
    pub fn from_query(query: &str) -> Self {
        let values = serde_html_form::from_str::<Vec<(String, String)>>(query)
            .unwrap_or_default()
            .into_iter()
            .collect();
        Self { values }
    }

    /// Get a raw string value by key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Parse a query parameter value as type `T`.
    ///
    /// Returns `None` if the key is absent or parsing fails.
    pub fn get_parsed<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.values.get(key).and_then(|v| v.parse().ok())
    }

    /// Get a parsed value, or return `default` if absent or unparseable.
    pub fn get_or<T: std::str::FromStr>(&self, key: &str, default: T) -> T {
        self.get_parsed(key).unwrap_or(default)
    }

    /// Check if a key exists in the query parameters.
    pub fn contains(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    /// Get reference to the underlying map.
    pub fn as_map(&self) -> &HashMap<String, String> {
        &self.values
    }
}

impl PathParams {
    pub fn new(values: HashMap<String, String>) -> Self {
        Self {
            values,
            raw: HashMap::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// The value as it arrived in the request path, not decoded.
    pub fn raw(&self, key: &str) -> Option<&str> {
        self.raw
            .get(key)
            .or_else(|| self.values.get(key))
            .map(String::as_str)
    }

    /// The value with every percent-encoding decoded once, `%2F` included.
    ///
    /// The value may contain `/`, a backslash, NUL or `..`: do not build a
    /// file path from it. A value that is not valid percent-encoded UTF-8 is
    /// returned as it arrived.
    pub fn decoded(&self, key: &str) -> Option<String> {
        self.raw(key)
            .map(|raw| percent_decode(raw).unwrap_or_else(|| raw.to_string()))
    }

    /// Parse a path parameter value as type `T`.
    ///
    /// Returns `None` if the key is absent or parsing fails.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let id: Option<Uuid> = params.get_parsed::<Uuid>("id");
    /// ```
    pub fn get_parsed<T: std::str::FromStr>(&self, key: &str) -> Option<T> {
        self.values.get(key).and_then(|v| v.parse().ok())
    }

    pub fn as_map(&self) -> &HashMap<String, String> {
        &self.values
    }

    pub fn into_inner(self) -> HashMap<String, String> {
        self.values
    }
}

/// Inject `QueryParams` into the Bus from request parts.
///
/// Called automatically by `HttpIngress` before user-provided `bus_injector`.
fn inject_query_params(parts: &http::request::Parts, bus: &mut ranvier_core::bus::Bus) {
    if let Some(query) = parts.uri.query() {
        bus.insert_shared(QueryParams::from_query(query));
    } else {
        bus.insert_shared(QueryParams::default());
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RouteSegment {
    Static(String),
    Param(String),
    Wildcard(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RoutePattern {
    raw: String,
    segments: Vec<RouteSegment>,
}

impl RoutePattern {
    fn parse(path: &str) -> Self {
        let segments = path_segments(path)
            .into_iter()
            .map(|segment| {
                if let Some(name) = segment.strip_prefix(':') {
                    if !name.is_empty() {
                        return RouteSegment::Param(name.to_string());
                    }
                }
                if let Some(name) = segment.strip_prefix('*') {
                    if !name.is_empty() {
                        return RouteSegment::Wildcard(name.to_string());
                    }
                }
                RouteSegment::Static(segment.to_string())
            })
            .collect();

        Self {
            raw: path.to_string(),
            segments,
        }
    }

    /// Whether the pattern matches a path split by [`path_segments`].
    ///
    /// Runs for every route until one matches, so it allocates nothing.
    fn matches(&self, path: &[&str]) -> bool {
        for (index, segment) in self.segments.iter().enumerate() {
            let matched = match segment {
                RouteSegment::Static(expected) => path.get(index) == Some(&expected.as_str()),
                RouteSegment::Param(_) => index < path.len(),
                // Takes the rest of the path, which may be empty.
                RouteSegment::Wildcard(_) => return index + 1 == self.segments.len(),
            };
            if !matched {
                return false;
            }
        }
        path.len() == self.segments.len()
    }

    /// The values of the `:name` and `*name` segments of a matching path.
    fn params(&self, path: &[&str]) -> PathParams {
        let mut params = PathParams::default();
        let mut insert = |name: &str, raw: &str, value: String| {
            if value != raw {
                params.raw.insert(name.to_string(), raw.to_string());
            }
            params.values.insert(name.to_string(), value);
        };
        for (index, segment) in self.segments.iter().enumerate() {
            match segment {
                RouteSegment::Static(_) => {}
                RouteSegment::Param(name) => {
                    insert(name, path[index], percent_decode_path_segment(path[index]));
                }
                RouteSegment::Wildcard(name) => {
                    let remaining = &path[index..];
                    let value = remaining
                        .iter()
                        .map(|segment| percent_decode_path_segment(segment))
                        .collect::<Vec<_>>()
                        .join("/");
                    insert(name, &remaining.join("/"), value);
                }
            }
        }
        params
    }
}

struct RouteEntry<R> {
    method: Method,
    pattern: RoutePattern,
    handler: RouteHandler<R>,
    /// Effective guard stack for this route in execution order.
    guard_descriptors: Vec<HttpGuardDescriptor>,
    contract: RouteContract,
}

/// What answers a request that no route matches.
enum Fallback<R> {
    Axon(RouteHandler<R>),
    Service(Route),
}

fn path_segments(path: &str) -> Vec<&str> {
    if path == "/" {
        return Vec::new();
    }

    path.trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn normalize_route_path(path: String) -> String {
    if path.is_empty() {
        return "/".to_string();
    }
    if path.starts_with('/') {
        path
    } else {
        format!("/{path}")
    }
}

/// The first registered route of `method` that matches `path`.
fn find_matching_route<'a, R>(
    routes: &'a [RouteEntry<R>],
    method: &Method,
    path: &[&str],
) -> Option<&'a RouteEntry<R>> {
    routes
        .iter()
        .find(|entry| entry.method == *method && entry.pattern.matches(path))
}

/// The methods `path` has routes for, as an `Allow` value; `None` if it has
/// none. `HEAD` belongs to every `GET` route.
fn allowed_methods<R>(routes: &[RouteEntry<R>], path: &[&str]) -> Option<http::HeaderValue> {
    let mut methods: Vec<&str> = Vec::new();
    let mut add = |method| {
        if !methods.contains(&method) {
            methods.push(method);
        }
    };
    for entry in routes {
        if entry.pattern.matches(path) {
            add(entry.method.as_str());
            if entry.method == Method::GET {
                add("HEAD");
            }
        }
    }
    if methods.is_empty() {
        return None;
    }
    http::HeaderValue::from_str(&methods.join(", ")).ok()
}

/// HTTP Ingress Circuit Builder.
///
/// Wires HTTP inputs to Ranvier Circuits. This is NOT a web server—it's a circuit wiring tool.
///
/// **Ingress is part of Schematic** (separate layer: Ingress → Circuit → Egress)
pub struct HttpIngress<R = ()> {
    /// Bind address (e.g., "127.0.0.1:3000")
    addr: Option<String>,
    /// Routes: (Method, RoutePattern, Handler)
    routes: Vec<RouteEntry<R>>,
    /// What answers unmatched requests.
    fallback: Option<Fallback<R>>,
    /// Layers in the order they were added; the last one is the outermost.
    layers: Vec<LayerFn>,
    /// Lifecycle callback invoked after listener bind succeeds.
    on_start: Option<LifecycleHook>,
    /// Lifecycle callback invoked when graceful shutdown finishes.
    on_shutdown: Option<LifecycleHook>,
    #[cfg(feature = "streaming")]
    on_stream_retained: Option<StreamRetainedHook>,
    /// Maximum time to wait for in-flight requests to drain.
    graceful_shutdown_timeout: Duration,
    /// Shared maximum tracked SSE task reservations.
    managed_task_capacity: usize,
    /// Injectors for every route, from `bus_from_extension`.
    extension_injectors: Vec<BusInjector>,
    /// Injectors and guards of the current registration scope.
    scope: RouteScope,
    /// Built-in health endpoint configuration.
    health: HealthConfig<R>,
    /// TLS configuration (feature-gated: `tls`)
    #[cfg(feature = "tls")]
    tls_config: Option<TlsAcceptorConfig>,
    /// Features: enable active intervention system routes
    active_intervention: bool,
    /// Optional policy registry for hot-reloads
    policy_registry: Option<ranvier_core::policy::PolicyRegistry>,
}

impl<R> HttpIngress<R>
where
    R: Clone + Send + Sync + 'static,
{
    /// Create a new empty HttpIngress builder.
    pub fn new() -> Self {
        Self {
            addr: None,
            routes: Vec::new(),
            fallback: None,
            layers: Vec::new(),
            on_start: None,
            on_shutdown: None,
            #[cfg(feature = "streaming")]
            on_stream_retained: None,
            graceful_shutdown_timeout: Duration::from_secs(30),
            managed_task_capacity: DEFAULT_MANAGED_TASK_CAPACITY,
            extension_injectors: Vec::new(),
            scope: RouteScope::default(),
            health: HealthConfig::default(),
            #[cfg(feature = "tls")]
            tls_config: None,
            active_intervention: false,
            policy_registry: None,
        }
    }

    /// Set the maximum live managed SSE task slots for this service.
    ///
    /// Default: 1024. Reservations are shared across service clones and count
    /// initialization slots as well as active producers/sessions. Zero rejects
    /// managed streaming/upgrade admission; ordinary HTTP routes remain available.
    /// This limit is not a connection limit or durable recovery storage capacity.
    pub fn managed_task_capacity(mut self, capacity: usize) -> Self {
        self.managed_task_capacity = capacity;
        self
    }

    // ── Server Configuration ─────────────────────────────────────────────

    /// Set the bind address for the server.
    pub fn bind(mut self, addr: impl Into<String>) -> Self {
        self.addr = Some(addr.into());
        self
    }

    // ── Policies & Intervention ───────────────────────────────────────────

    /// Enable active intervention endpoints (`/_system/intervene/*`).
    /// These endpoints allow external tooling (like Ranvier Studio) to pause,
    /// inspect, and forcefully resume or re-route in-flight workflow instances.
    pub fn active_intervention(mut self) -> Self {
        self.active_intervention = true;
        self
    }

    /// Attach a policy registry for hot-reloads.
    pub fn policy_registry(mut self, registry: ranvier_core::policy::PolicyRegistry) -> Self {
        self.policy_registry = Some(registry);
        self
    }

    // ── Lifecycle Hooks ───────────────────────────────────────────────────

    /// Register a lifecycle callback invoked when the server starts listening.
    pub fn on_start<F>(mut self, callback: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.on_start = Some(Arc::new(callback));
        self
    }

    /// Register a lifecycle callback invoked after graceful shutdown completes.
    pub fn on_shutdown<F>(mut self, callback: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.on_shutdown = Some(Arc::new(callback));
        self
    }

    /// Receive SSE streams that are held for recovery review.
    ///
    /// Called once per stream whose Saga compensation did not finish or whose
    /// durability write was not acknowledged. Use the handle to reconcile and
    /// then `release_settled_until`. Without a callback such streams are
    /// logged at warn level and kept until shutdown. The callback must not
    /// block; spawn async work.
    #[cfg(feature = "streaming")]
    pub fn on_stream_retained<F>(mut self, callback: F) -> Self
    where
        F: Fn(RetainedStream) + Send + Sync + 'static,
    {
        self.on_stream_retained = Some(Arc::new(callback));
        self
    }

    /// Configure graceful shutdown timeout for in-flight request draining.
    pub fn graceful_shutdown(mut self, timeout: Duration) -> Self {
        self.graceful_shutdown_timeout = timeout;
        self
    }

    /// Apply a `RanvierConfig` to this builder.
    ///
    /// Reads server settings (bind address, shutdown timeout) from the config
    /// and initializes telemetry if an OTLP endpoint is configured.
    /// Logging should be initialized separately via `config.init_logging()`.
    pub fn config(mut self, config: &ranvier_core::config::RanvierConfig) -> Self {
        self.addr = Some(config.bind_addr());
        self.graceful_shutdown_timeout = config.shutdown_timeout();
        config.init_telemetry();
        self
    }

    /// Enable TLS with certificate and key PEM files (requires `tls` feature).
    #[cfg(feature = "tls")]
    pub fn tls(mut self, cert_path: impl Into<String>, key_path: impl Into<String>) -> Self {
        self.tls_config = Some(TlsAcceptorConfig {
            cert_path: cert_path.into(),
            key_path: key_path.into(),
        });
        self
    }

    // ── Middleware Layers ──────────────────────────────────────────────────

    /// Wrap the whole service in a tower layer.
    ///
    /// A layer sees every request: routes, health endpoints, the fallback and
    /// paths nothing matches. The layer added last is the outermost one, so it
    /// sees the request first; inside a `tower::ServiceBuilder` the order reads
    /// top to bottom. Layers run before the Bus exists; use
    /// [`bus_from_extension`](Self::bus_from_extension) to hand a value on.
    ///
    /// An `Err` from a layer becomes a `500` response. A layer that is
    /// configured wrongly panics when the service is assembled, at the start of
    /// [`run`](Self::run), not in this call.
    ///
    /// Two layers need care:
    ///
    /// - Time limits: `tower_http::timeout::TimeoutLayer` drops the running
    ///   Axon, so nothing reports where it stopped. Use
    ///   [`timeout_layer`](Self::timeout_layer) for the limit and the
    ///   `tower-http` one only as a longer, outer safety net.
    /// - `tower_http::trace::TraceLayer`: add it with its own `layer` call.
    ///   Its response body has no default value, which `CorsLayer` and
    ///   `TimeoutLayer` need when they wrap it inside one `ServiceBuilder`.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use tower::ServiceBuilder;
    /// use tower_http::{compression::CompressionLayer, cors::CorsLayer, trace::TraceLayer};
    ///
    /// Ranvier::http()
    ///     .get("/api/orders", orders)
    ///     .layer(
    ///         ServiceBuilder::new()
    ///             .layer(CorsLayer::permissive())
    ///             .layer(CompressionLayer::new()),
    ///     )
    ///     .layer(TraceLayer::new_for_http())
    /// ```
    pub fn layer<L, B>(mut self, layer: L) -> Self
    where
        L: tower_layer::Layer<Route> + Send + Sync + 'static,
        L::Service: tower_service::Service<Request<Body>, Response = Response<B>>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower_service::Service<Request<Body>>>::Error: Into<BoxError>,
        <L::Service as tower_service::Service<Request<Body>>>::Future: Send + 'static,
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        self.layers.push(erase_layer(layer));
        self
    }

    /// Give every request a deadline and stop its Axon cooperatively.
    ///
    /// At the deadline the running Axon is cancelled and still reports where it
    /// stopped: `408 Request Timeout`, or `409 Conflict` with
    /// `reconciliation_required` when a step may have taken effect.
    pub fn timeout_layer(mut self, timeout: Duration) -> Self {
        self.layers.push(Box::new(move |inner| {
            Route::from_fn(move |mut request| {
                let extensions = request.extensions_mut();
                if let Some(parent) = extensions.get::<RequestCancellationToken>() {
                    let deadline = parent.0.child_with_deadline(timeout);
                    extensions.insert(RequestCancellationToken(deadline));
                }
                inner.run(request)
            })
        }));
        self
    }

    /// Copy a request extension into the Bus of every route.
    ///
    /// This is the bridge from tower layers to Transitions: a layer inserts a
    /// `T` into the request extensions, and Transitions read it from the Bus.
    /// Requests without a `T` get none. Unlike
    /// [`bus_injector`](Self::bus_injector) it also applies to routes that were
    /// registered before this call.
    pub fn bus_from_extension<T>(mut self) -> Self
    where
        T: Clone + Send + Sync + 'static,
    {
        self.extension_injectors.push(Arc::new(|parts, bus| {
            if let Some(value) = parts.extensions.get::<T>() {
                bus.insert_shared(value.clone());
            }
        }));
        self
    }

    /// Register a request-context injector executed before each circuit run.
    ///
    /// Use this to bridge adapter-layer context (request extensions/headers)
    /// into explicit Bus resources consumed by Transitions.
    ///
    /// Like a guard, an injector applies to the routes registered **after**
    /// it. [`bus_from_extension`](Self::bus_from_extension) applies to every
    /// route.
    pub fn bus_injector<F>(mut self, injector: F) -> Self
    where
        F: Fn(&http::request::Parts, &mut Bus) + Send + Sync + 'static,
    {
        self.scope.bus_injectors.push(Arc::new(injector));
        self
    }

    /// Register a Guard for HTTP request validation.
    ///
    /// Guards are executed after Bus injection but before the circuit runs.
    /// They can inject data into the Bus (e.g., parsed headers), validate
    /// requests (returning error responses on rejection), and extract
    /// Bus data into response headers.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use ranvier_http::guard::AuthGuard;
    ///
    /// Ranvier::http()
    ///     .guard(AuthGuard::<()>::bearer(vec!["secret".into()]))
    ///     .get("/api/data", data_circuit)
    ///     .run(())
    ///     .await
    /// ```
    pub fn guard(mut self, guard: impl GuardIntegration) -> Self {
        self.scope
            .add_guard(register_guard(guard), HttpGuardDescriptor::global);
        self
    }

    // ── Introspection ────────────────────────────────────────────────────

    /// Export route metadata snapshot for external tooling.
    pub fn route_descriptors(&self) -> Vec<HttpRouteDescriptor> {
        let mut descriptors = self
            .routes
            .iter()
            .map(|entry| {
                let mut desc =
                    HttpRouteDescriptor::new(entry.method.clone(), entry.pattern.raw.clone());
                desc.guards = entry.guard_descriptors.clone();
                desc.contract = entry.contract.clone();
                desc
            })
            .collect::<Vec<_>>();
        let internal = |path: &String| {
            HttpRouteDescriptor::new(Method::GET, path.clone())
                .with_contract(RouteContract::internal())
        };

        if let Some(path) = &self.health.health_path {
            descriptors.push(internal(path));
        }
        if let Some(path) = &self.health.readiness_path {
            descriptors.push(internal(path));
        }
        if let Some(path) = &self.health.liveness_path {
            descriptors.push(internal(path));
        }

        descriptors
    }

    // ── Health & Readiness ────────────────────────────────────────────────

    /// Enable built-in health endpoint at the given path.
    ///
    /// The endpoint returns JSON with status and check results.
    /// If no checks are registered, status is always `ok`.
    pub fn health_endpoint(mut self, path: impl Into<String>) -> Self {
        self.health.health_path = Some(normalize_route_path(path.into()));
        self
    }

    /// Register an async health check used by `/health` and `/ready` probes.
    ///
    /// `Err` values are converted to strings and surfaced in the JSON response.
    pub fn health_check<F, Fut, Err>(mut self, name: impl Into<String>, check: F) -> Self
    where
        F: Fn(Arc<R>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Err>> + Send + 'static,
        Err: ToString + Send + 'static,
    {
        if self.health.health_path.is_none() {
            self.health.health_path = Some("/health".to_string());
        }

        let check_fn: HealthCheckFn<R> = Arc::new(move |resources: Arc<R>| {
            let fut = check(resources);
            Box::pin(async move { fut.await.map_err(|error| error.to_string()) })
        });

        self.health.checks.push(NamedHealthCheck {
            name: name.into(),
            check: check_fn,
        });
        self
    }

    /// Enable readiness/liveness probe separation with explicit paths.
    pub fn readiness_liveness(
        mut self,
        readiness_path: impl Into<String>,
        liveness_path: impl Into<String>,
    ) -> Self {
        self.health.readiness_path = Some(normalize_route_path(readiness_path.into()));
        self.health.liveness_path = Some(normalize_route_path(liveness_path.into()));
        self
    }

    /// Enable readiness/liveness probes at `/ready` and `/live`.
    pub fn readiness_liveness_default(self) -> Self {
        self.readiness_liveness("/ready", "/live")
    }

    // ── Routing ──────────────────────────────────────────────────────────

    /// Register a route with GET method.
    pub fn route<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::GET, path, circuit)
    }
    /// Register a route with a specific HTTP method.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// Ranvier::http()
    ///     .route_method(Method::POST, "/users", create_user_circuit)
    /// ```
    pub fn route_method<Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.add_route(method, path, circuit, None, |_| Ok(()), outcome_to_response)
    }

    /// Register a route with a custom mapping from the Axon's error to a response.
    pub fn route_method_with_error<Out, E, H>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            None,
            |_| Ok(()),
            move |outcome| outcome_to_response_with_error(outcome, |error| error_handler(error)),
        )
    }

    /// Register a route with a typed JSON body and a custom mapping from the
    /// Axon's error to a response.
    ///
    /// A body that cannot be read or parsed is answered before the Axon runs;
    /// see [`ErrorMessage`](crate::ErrorMessage) to give that answer the
    /// application's own format.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// Ranvier::http().route_method_typed_with_error(
    ///     Method::PUT,
    ///     "/api/orders/:id",
    ///     update_order, // Axon<UpdateOrder, Json<Order>, OrderError, R>
    ///     |error: &OrderError| error.to_response(),
    /// )
    /// ```
    pub fn route_method_typed_with_error<T, Out, E, H>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            Some(ContentContract::json(Some(TypeSchema::read::<T>()))),
            parse_json_body,
            move |outcome| outcome_to_response_with_error(outcome, |error| error_handler(error)),
        )
    }

    /// Register one route in the current scope. With a `body` the request body
    /// is read and passed to `decode`.
    fn add_route<In, Out, E, D, W>(
        mut self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<In, Out, E, R>,
        body: Option<ContentContract>,
        decode: D,
        respond: W,
    ) -> Self
    where
        In: Send + Sync + Serialize + DeserializeOwned + 'static,
        Out: Send + Sync + Serialize + DeserializeOwned + 'static,
        E: Send + Sync + Serialize + DeserializeOwned + std::fmt::Debug + 'static,
        D: Fn(&[u8]) -> Result<In, HttpResponse> + Send + Sync + 'static,
        W: Fn(Outcome<Out, E>) -> HttpResponse + Send + Sync + 'static,
    {
        let (path, contract, scope) = self.open(path.into(), body);
        let handler = axon_handler(
            scope,
            (method.to_string(), path.clone()),
            circuit,
            contract.request.is_some(),
            decode,
            respond,
        );
        self.routes.push(RouteEntry {
            method,
            pattern: RoutePattern::parse(&path),
            handler,
            guard_descriptors: self.scope.guard_descriptors.clone(),
            contract,
        });
        self
    }

    /// Take a [`RouteSpec`] apart into path, contract and the scope of the route.
    fn open(
        &self,
        spec: RouteSpec,
        request: Option<ContentContract>,
    ) -> (String, RouteContract, RouteScope) {
        let mut scope = self.scope.clone();
        scope.inputs = spec.inputs;
        let mut contract = spec.contract;
        contract.request = request;
        (spec.path, contract, scope)
    }

    /// Record the body the route registered last answers `200` with.
    fn answers(mut self, content: ContentContract) -> Self {
        if let Some(route) = self.routes.last_mut() {
            route.contract.answers(content);
        }
        self
    }

    /// Internal: register a typed-body route.
    ///
    /// `T: JsonSchema` enables automatic OpenAPI request body schema generation.
    fn route_method_typed<T, Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            Some(ContentContract::json(Some(TypeSchema::read::<T>()))),
            parse_json_body,
            outcome_to_response,
        )
    }

    pub fn get<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::GET, path, circuit)
    }

    pub fn get_with_error<Out, E, H>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.route_method_with_error(Method::GET, path, circuit, error_handler)
    }

    pub fn post<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::POST, path, circuit)
    }

    /// Register a POST route with type-safe JSON body deserialization.
    ///
    /// The request body is automatically deserialized as `T` and passed as
    /// the Axon input. Returns `400 Bad Request` on deserialization failure.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// #[derive(Deserialize, Serialize, Clone)]
    /// struct CreateOrder { product_id: String, quantity: u32 }
    ///
    /// let ingress = HttpIngress::new()
    ///     .post_typed::<CreateOrder, _, _>("/api/orders", order_pipeline());
    /// // order_pipeline() is Axon<CreateOrder, OrderResponse, E, R>
    /// ```
    pub fn post_typed<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed::<T, Out, E>(Method::POST, path, circuit)
    }

    /// Register a PUT route with type-safe JSON body deserialization.
    ///
    /// See [`post_typed`](Self::post_typed) for details.
    pub fn put_typed<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed::<T, Out, E>(Method::PUT, path, circuit)
    }

    /// Register a PATCH route with type-safe JSON body deserialization.
    ///
    /// See [`post_typed`](Self::post_typed) for details.
    pub fn patch_typed<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed::<T, Out, E>(Method::PATCH, path, circuit)
    }

    /// Internal: register a JSON-body route **without** `JsonSchema` requirement.
    ///
    /// Identical to [`route_method_typed`] but omits the `schemars::JsonSchema` bound
    /// and does not generate an OpenAPI request body schema.
    /// Use `post_json`/`put_json`/`patch_json` for public access.
    fn route_method_json<T, Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + serde::Serialize + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            Some(ContentContract::json(None)),
            parse_json_body,
            outcome_to_response,
        )
    }

    /// Register a POST route with JSON body deserialization — **no `JsonSchema` required**.
    ///
    /// Unlike [`post_typed`](Self::post_typed), this method does not generate an OpenAPI
    /// request body schema. Use this for internal APIs or rapid prototyping where
    /// `schemars::JsonSchema` derive is unnecessary.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// // T only needs Deserialize + Serialize — no JsonSchema derive needed
    /// .post_json::<MyRequest, _, _>("/api/internal", pipeline)
    /// ```
    pub fn post_json<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + serde::Serialize + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json::<T, Out, E>(Method::POST, path, circuit)
    }

    /// Register a PUT route with JSON body deserialization — **no `JsonSchema` required**.
    ///
    /// See [`post_json`](Self::post_json) for details.
    pub fn put_json<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + serde::Serialize + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json::<T, Out, E>(Method::PUT, path, circuit)
    }

    /// Register a PATCH route with JSON body deserialization — **no `JsonSchema` required**.
    ///
    /// See [`post_json`](Self::post_json) for details.
    pub fn patch_json<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + serde::Serialize + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json::<T, Out, E>(Method::PATCH, path, circuit)
    }

    pub fn put<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::PUT, path, circuit)
    }

    pub fn delete<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::DELETE, path, circuit)
    }

    pub fn patch<Out, E>(self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method(Method::PATCH, path, circuit)
    }

    // ── JSON-out routes: Out: Serialize (no IntoResponse required) ──
    //
    // These methods auto-serialize the Outcome<Out, E> as JSON at the route boundary.
    // Transitions return domain types; the HTTP layer handles serialization.
    // See PHILOSOPHY.md §5 "Infrastructure as Boundary".

    /// Internal: register a bodiless route with JSON auto-serialization.
    ///
    /// Unlike `route_method_with_error`, the `Out` type does NOT need
    /// `IntoResponse` — only `Serialize`. The framework serializes `Out` as JSON
    /// and records its JSON Schema in the contract of the route.
    fn route_method_json_out<Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            None,
            |_| Ok(()),
            outcome_to_json_response,
        )
        .answers(ContentContract::json(Some(TypeSchema::written::<Out>())))
    }

    /// Internal: register a typed-body route with JSON auto-serialization.
    ///
    /// Combines typed body deserialization (like `route_method_typed`) with
    /// JSON output serialization (like `route_method_json_out`).
    fn route_method_typed_json_out_with_validation<T, Out, E, V>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
        validate: V,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        V: Fn(&T) -> Result<(), HttpResponse> + Send + Sync + 'static,
    {
        self.add_route(
            method,
            path,
            circuit,
            Some(ContentContract::json(Some(TypeSchema::read::<T>()))),
            move |content| {
                let input = parse_json_body(content)?;
                validate(&input)?;
                Ok(input)
            },
            outcome_to_json_response,
        )
        .answers(ContentContract::json(Some(TypeSchema::written::<Out>())))
    }

    fn route_method_typed_json_out<T, Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed_json_out_with_validation(
            method,
            path,
            circuit,
            skip_request_validation::<T>,
        )
    }

    #[cfg(feature = "validation")]
    fn route_method_validated_json_out<T, Out, E>(
        self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed_json_out_with_validation(
            method,
            path,
            circuit,
            validate_json_body::<T>,
        )
    }

    /// GET route with JSON auto-serialization.
    ///
    /// The Transition returns a domain type (`Out: Serialize`); the HTTP boundary
    /// serializes it to JSON. Unlike [`get`](Self::get), `Out` does NOT need
    /// `IntoResponse`. Its JSON Schema becomes part of the
    /// [`RouteContract`]; for a field of a foreign type without `JsonSchema`,
    /// name one that looks the same in JSON: `#[schemars(with = "String")]`.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// struct ApiResponse { items: Vec<Item> }
    ///
    /// // Transition returns Outcome<ApiResponse, AppError>
    /// .get_json_out("/api/items", list_items_axon)
    /// // Response: 200 OK, Content-Type: application/json, body: {"items":[...]}
    /// ```
    pub fn get_json_out<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json_out(Method::GET, path, circuit)
    }

    /// DELETE route with JSON auto-serialization.
    ///
    /// See [`get_json_out`](Self::get_json_out) for details.
    pub fn delete_json_out<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json_out(Method::DELETE, path, circuit)
    }

    /// POST route (bodyless) with JSON auto-serialization.
    ///
    /// Registers a POST endpoint that takes no request body and returns a
    /// JSON-serialized response. Useful for action endpoints like
    /// `/api/interfaces/:id/copy` or `/api/cache/clear` where the POST
    /// semantics indicate a state change but no input body is needed.
    ///
    /// See [`get_json_out`](Self::get_json_out) for details.
    pub fn post_json_out<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_json_out(Method::POST, path, circuit)
    }

    /// Create a route group with a shared path prefix and guards.
    ///
    /// Routes registered inside the group closure inherit the prefix and all
    /// guards added via [`RouteGroup::guard`]. Group guards are scoped: they
    /// apply only to routes inside the group and do not affect routes
    /// registered after the group.
    ///
    /// # Nesting
    ///
    /// Groups can be nested without a framework-imposed depth limit. Prefixes
    /// and guards compose in declaration order at every level.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// Ranvier::http()
    ///     .group("/api", |g| g
    ///         .guard(RbacGuard::authenticated(&jwt_secret))
    ///         .get_json_out("/departments", dept_list)
    ///         .get_json_out("/departments/:id", dept_detail)
    ///         .group("/admin", |a| a
    ///             .guard(RbacGuard::require_role(&jwt_secret, "admin"))
    ///             .post_typed_json_out("/users", user_create)
    ///         )
    ///     )
    /// ```
    pub fn group(self, prefix: &str, f: impl FnOnce(RouteGroup<R>) -> RouteGroup<R>) -> Self {
        let saved_scope = self.scope.clone();
        let group = f(RouteGroup {
            ingress: self,
            prefix: prefix.to_string(),
        });
        let mut ingress = group.ingress;
        ingress.scope = saved_scope;
        ingress
    }

    /// POST with typed JSON body and JSON auto-serialization.
    ///
    /// Combines `post_typed` (typed body with `JsonSchema`) with automatic
    /// JSON output serialization. The Transition returns `Outcome<Out, E>`
    /// where `Out: Serialize + JsonSchema`; the framework handles JSON conversion.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// #[derive(Deserialize, Serialize, JsonSchema)]
    /// struct CreateOrder { product_id: String }
    ///
    /// #[derive(Serialize, Deserialize, JsonSchema)]
    /// struct OrderResponse { id: Uuid, status: String }
    ///
    /// // Transition: Outcome<OrderResponse, AppError>
    /// .post_typed_json_out::<CreateOrder, _, _>("/api/orders", create_order_axon)
    /// ```
    pub fn post_typed_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed_json_out::<T, Out, E>(Method::POST, path, circuit)
    }

    /// PUT with typed JSON body and JSON auto-serialization.
    ///
    /// See [`post_typed_json_out`](Self::post_typed_json_out) for details.
    pub fn put_typed_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed_json_out::<T, Out, E>(Method::PUT, path, circuit)
    }

    /// PATCH with typed JSON body and JSON auto-serialization.
    ///
    /// See [`post_typed_json_out`](Self::post_typed_json_out) for details.
    pub fn patch_typed_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_typed_json_out::<T, Out, E>(Method::PATCH, path, circuit)
    }

    /// POST with validated typed JSON body and JSON auto-serialization.
    ///
    /// This is the opt-in validation variant of
    /// [`post_typed_json_out`](Self::post_typed_json_out). It is available
    /// when the `validation` feature is enabled and runs `validator::Validate`
    /// after JSON deserialization and before the Transition executes.
    #[cfg(feature = "validation")]
    pub fn post_validated_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_validated_json_out::<T, Out, E>(Method::POST, path, circuit)
    }

    /// PUT with validated typed JSON body and JSON auto-serialization.
    ///
    /// See [`post_validated_json_out`](Self::post_validated_json_out) for details.
    #[cfg(feature = "validation")]
    pub fn put_validated_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_validated_json_out::<T, Out, E>(Method::PUT, path, circuit)
    }

    /// PATCH with validated typed JSON body and JSON auto-serialization.
    ///
    /// See [`post_validated_json_out`](Self::post_validated_json_out) for details.
    #[cfg(feature = "validation")]
    pub fn patch_validated_json_out<T, Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_validated_json_out::<T, Out, E>(Method::PATCH, path, circuit)
    }

    pub fn post_with_error<Out, E, H>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.route_method_with_error(Method::POST, path, circuit, error_handler)
    }

    pub fn put_with_error<Out, E, H>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.route_method_with_error(Method::PUT, path, circuit, error_handler)
    }

    pub fn delete_with_error<Out, E, H>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.route_method_with_error(Method::DELETE, path, circuit, error_handler)
    }

    pub fn patch_with_error<Out, E, H>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        self.route_method_with_error(Method::PATCH, path, circuit, error_handler)
    }

    // ── SSE Streaming API ───────────────────────────────────────────────

    /// Register a POST route that executes a `StreamingAxon` and responds
    /// with Server-Sent Events (SSE).
    ///
    /// The Axon prefix runs first (`() → Out`), then the `StreamingTransition`
    /// produces a stream of items. Each item is serialized as JSON and sent
    /// as an SSE `data:` frame. When the stream completes, a `data: [DONE]`
    /// sentinel is sent.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let streaming = Axon::simple::<String>("chat")
    ///     .then(ClassifyIntent)
    ///     .then_stream(SynthesizeStream);
    ///
    /// Ranvier::http()
    ///     .post_sse("/api/chat/stream", streaming)
    ///     .run().await;
    /// ```
    #[cfg(feature = "streaming")]
    pub fn post_sse<Out, Item, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: ranvier_runtime::StreamingAxon<(), Out, Item, E, R>,
    ) -> Self
    where
        Out: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        Item: serde::Serialize + Send + Sync + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_sse_internal::<(), Out, Item, E>(Method::POST, path, circuit, None)
    }

    /// Like `post_sse`, but with type-safe JSON body deserialization.
    ///
    /// The request body is deserialized as `T` and passed as the
    /// `StreamingAxon` input. Returns `400 Bad Request` on parse failure.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let streaming = Axon::typed::<ChatRequest, String>("chat")
    ///     .then(ClassifyIntent)
    ///     .then_stream(SynthesizeStream);
    ///
    /// Ranvier::http()
    ///     .post_sse_typed::<ChatRequest, _, _, _>("/api/chat/stream", streaming)
    ///     .run().await;
    /// ```
    #[cfg(feature = "streaming")]
    pub fn post_sse_typed<T, Out, Item, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: ranvier_runtime::StreamingAxon<T, Out, Item, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        Item: serde::Serialize + Send + Sync + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_sse_internal::<T, Out, Item, E>(
            Method::POST,
            path,
            circuit,
            Some(ContentContract::json(Some(TypeSchema::read::<T>()))),
        )
    }

    /// Internal: Register an SSE streaming route.
    #[cfg(feature = "streaming")]
    fn route_sse_internal<T, Out, Item, E>(
        mut self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: ranvier_runtime::StreamingAxon<T, Out, Item, E, R>,
        body: Option<ContentContract>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + serde::Serialize + 'static,
        Out: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        Item: serde::Serialize + Send + Sync + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let (path_str, contract, scope) = self.open(path.into(), body);
        let needs_body = contract.request.is_some();
        let route = Arc::new((scope, circuit));
        let path_for_pattern = path_str.clone();
        let path_for_handler = path_str;
        let method_for_pattern = method.clone();
        let method_for_handler = method;

        let handler: RouteHandler<R> = Arc::new(move |parts, body, app| {
            let route = route.clone();
            let path = path_for_handler.clone();
            let method = method_for_handler.clone();

            Box::pin(async move {
                let request_id = RequestId::of(&parts);
                let span = tracing::info_span!(
                    "SSERequest",
                    ranvier.http.method = %method,
                    ranvier.http.path = %path,
                    ranvier.http.request_id = %request_id.0
                );

                async move {
                    let owner = request_task_owner(&parts);
                    let task_reservation = match &owner {
                        Some(owner) => match owner.reserve().await {
                            Ok(reservation) => Some(reservation),
                            Err(TaskReservationError::Closed) => return task_admission_closed_response(false),
                            Err(TaskReservationError::Capacity) => return task_capacity_response(),
                        },
                        None => None,
                    };
                    // Reserve stream custody before any request callback runs.
                    let retained_hook = owner.as_ref().and_then(|owner| owner.on_stream_retained.clone());
                    let supervisor = owner.map(|owner| owner.streams).unwrap_or_else(|| {
                        Arc::new(ranvier_runtime::streaming_supervisor::StreamSupervisor::new(1))
                    });
                    let retained_route = (method.clone(), path.clone(), retained_hook);
                    let stream_reservation = match supervisor.reserve() {
                        Ok(reservation) => reservation,
                        Err(ranvier_runtime::streaming_supervisor::StreamReservationError::RecoveryCapacity) => {
                            return stream_capacity_response();
                        }
                        Err(_) => return task_admission_closed_response(false),
                    };

                    let (scope, circuit) = &*route;
                    let bus = match scope.enter(&parts, request_id, &app).await {
                        Ok(bus) => bus,
                        Err(response) => return response,
                    };
                    // Untyped routes have `T = ()`, which is JSON `null`.
                    let content = if needs_body {
                        read_body(body).await
                    } else {
                        Ok(Bytes::from_static(b"null"))
                    };
                    let input: T = match content.and_then(|content| parse_json_body(&content)) {
                        Ok(input) => input,
                        Err(response) => return scope.decorate(&bus, response),
                    };

                    // Guards wrote their response values into the Bus; read them
                    // now, because the supervised stream takes ownership of it.
                    let mut extracted_headers = http::HeaderMap::new();
                    for extractor in &scope.response_extractors {
                        extractor(&bus, &mut extracted_headers);
                    }
                    // The supervisor owns prefix, initializer, producer and Saga
                    // cleanup under the request's cancellation owner.
                    let request_token = bus.cancellation_token().cloned().unwrap_or_default();
                    let (ticket, context) = match stream_reservation.with_context(|| {
                        ranvier_runtime::streaming_axon::OwnedStreamContext::try_new(app.resources.clone(), bus)
                    }) {
                        Ok(pair) => pair,
                        Err(_) => {
                            return json_error_response(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Internal: stream context rejected",
                            );
                        }
                    };
                    let prepared = match ticket.prepare(circuit, context, input, SSE_CLEANUP_GRACE, None) {
                        Ok(prepared) => prepared,
                        Err(ranvier_runtime::streaming_supervisor::StreamPrepareError::Staging(rejected)) => {
                            let _ = rejected
                                .retire_unstarted_until(tokio::time::Instant::now() + Duration::from_secs(5))
                                .await;
                            return task_admission_closed_response(false);
                        }
                        Err(_) => {
                            return json_error_response(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Internal: stream preparation rejected",
                            );
                        }
                    };
                    let mut invocation = match prepared.start(request_token).await {
                        Ok(invocation) => invocation,
                        Err(rejected) => {
                            let _ = rejected
                                .retire_unstarted_until(tokio::time::Instant::now() + Duration::from_secs(5))
                                .await;
                            return task_admission_closed_response(false);
                        }
                    };
                    let settle_deadline = || {
                        tokio::time::Instant::now() + SSE_CLEANUP_GRACE + Duration::from_secs(5)
                    };
                    if invocation.readiness.initialized().await.is_err() {
                        // Not ready: map the original report, then release or retain.
                        let report = invocation.report().clone();
                        let completion = report.take_report_until(settle_deadline()).await;
                        drop(invocation);
                        settle_stream_custody(&report, &retained_route).await;
                        use ranvier_runtime::StreamInitializationReport;
                        use ranvier_runtime::streaming_report_handle::SupervisedStreamCompletion;
                        let initialized = match completion {
                            Ok(SupervisedStreamCompletion::Report(initialized)) => initialized,
                            _ => {
                                return stream_reconciliation_response(
                                    StatusCode::INTERNAL_SERVER_ERROR,
                                    serde_json::json!({"error": "Streaming frame did not report", "reconciliation_required": true}),
                                );
                            }
                        };
                        match initialized {
                            StreamInitializationReport::Ready { prefix, .. } => {
                                if let Some((status, payload)) = crate::response::durability_rejection(&prefix) {
                                    return stream_reconciliation_response(status, payload);
                                }
                                return stream_reconciliation_response(StatusCode::INTERNAL_SERVER_ERROR, serde_json::json!({"error": "Streaming initialization was not observed", "reconciliation_required": true}));
                            }
                            StreamInitializationReport::Rejected { prefix } => {
                                if matches!(&prefix, ranvier_runtime::ExecutionReport::Unconfirmed { .. }
                                    | ranvier_runtime::ExecutionReport::BlockedBeforeEffect { .. })
                                    || prefix.cleanup().is_some_and(|cleanup| !cleanup.is_complete()) {
                                    // The runtime retains the typed result. Public operational
                                    // rejection must not serialize private prefix output/errors.
                                    let safe = prefix.map_result(|_| ());
                                    if let Some((status, payload)) = crate::response::durability_rejection(&safe) {
                                        return stream_reconciliation_response(status, payload);
                                    }
                                    return json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "Execution durability requires reconciliation");
                                }
                                let terminal = match prefix {
                                    ranvier_runtime::ExecutionReport::Unpersisted { result, .. }
                                    | ranvier_runtime::ExecutionReport::NotRequested { result, .. }
                                    | ranvier_runtime::ExecutionReport::Recorded { result, .. } => result,
                                    _ => return json_error_response(StatusCode::INTERNAL_SERVER_ERROR, "Execution durability requires reconciliation"),
                                };
                                match terminal {
                                    ExecutionTerminal::Cancelled(context) => return cancellation_http_response(&context),
                                    ExecutionTerminal::Outcome(Outcome::Emit(event, _)) => {
                                        if let Some(response) = crate::service::reserved_event_response(&event) {
                                            return response.map(BodyExt::boxed);
                                        }
                                    }
                                    _ => {},
                                }
                                return stream_reconciliation_response(StatusCode::INTERNAL_SERVER_ERROR, serde_json::json!({"error": "Streaming prefix rejected initialization"}));
                            }
                            StreamInitializationReport::Cancelled { prefix, context, initialization, initialization_cleanup } => {
                                if let Some((status, payload)) = crate::response::durability_rejection(&prefix) {
                                    return stream_reconciliation_response(status, payload);
                                }
                                let (status, message) = cancellation_status_message(&context);
                                return stream_reconciliation_response(status, serde_json::json!({
                                    "error": message, "reason": context.reason, "prefix": prefix,
                                    "initialization": initialization, "initialization_cleanup": initialization_cleanup, "initialization_cleanup_complete": initialization_cleanup.as_ref().map(ranvier_runtime::SagaRollbackReport::is_complete), "reconciliation_required": true
                                }));
                            }
                            StreamInitializationReport::Failed { prefix, initialization, initialization_cleanup, .. } => {
                                if let Some((status, payload)) = crate::response::durability_rejection(&prefix) {
                                    return stream_reconciliation_response(status, payload);
                                }
                                tracing::error!(failure_source = "stream_init", "Streaming initialization failed");
                                return stream_reconciliation_response(StatusCode::INTERNAL_SERVER_ERROR, serde_json::json!({"error": "Streaming initialization failed", "prefix": prefix, "initialization": initialization, "initialization_cleanup": initialization_cleanup, "initialization_cleanup_complete": initialization_cleanup.as_ref().map(ranvier_runtime::SagaRollbackReport::is_complete), "reconciliation_required": true}));
                            }
                        }
                    }

                    // Bridge supervised items → mpsc channel → SSE frames.
                    let buffer_size = circuit.buffer_size;
                    let (tx, mut rx) = tokio::sync::mpsc::channel::<Bytes>(buffer_size);

                    let producer_task = async move {
                        let mut disconnected = false;
                        let mut aborted: Option<&'static str> = None;
                        loop {
                            // The supervised producer may stay Pending forever;
                            // body drop must still request its cancellation.
                            let item = tokio::select! {
                                biased;
                                _ = tx.closed() => {
                                    tracing::info!("SSE client disconnected");
                                    invocation.cancel(ranvier_core::CancellationReason::ClientDisconnected);
                                    disconnected = true;
                                    break;
                                }
                                item = invocation.items.recv() => match item {
                                    Some(item) => item,
                                    None => break,
                                },
                            };
                            let text = match serde_json::to_string(&item) {
                                Ok(json) => format!("data: {}\n\n", json),
                                Err(_) => {
                                    tracing::error!(failure_source = "stream_item_encode", "SSE item encoding failed");
                                    invocation.cancel(ranvier_core::CancellationReason::Explicit);
                                    aborted = Some("event: error\ndata: {\"message\":\"serialization error\",\"code\":\"serialize_error\"}\n\n");
                                    break;
                                }
                            };
                            if tx.send(Bytes::from(text)).await.is_err() {
                                tracing::info!("SSE client disconnected");
                                invocation.cancel(ranvier_core::CancellationReason::ClientDisconnected);
                                disconnected = true;
                                break;
                            }
                        }
                        // Wait for the frame's own end: cleanup and the end record
                        // are written before the report settles.
                        let report = invocation.report().clone();
                        let _ = report.settle_until(settle_deadline()).await;
                        drop(invocation);
                        if !disconnected {
                            let frame = aborted.unwrap_or_else(|| sse_terminal_frame(&report));
                            let _ = tx.send(Bytes::from_static(frame.as_bytes())).await;
                        }
                        settle_stream_custody(&report, &retained_route).await;
                    };
                    if let Some(reservation) = task_reservation {
                        if reservation.start(producer_task).is_err() {
                            // The supervisor keeps the stream; drop requested cancellation.
                            return task_admission_closed_response(true);
                        }
                    } else {
                        tokio::spawn(producer_task);
                    }

                    // Receive channel → frame stream (this is Sync-safe)
                    let frame_stream = async_stream::stream! {
                        while let Some(bytes) = rx.recv().await {
                            yield Ok::<http_body::Frame<Bytes>, std::convert::Infallible>(
                                http_body::Frame::data(bytes)
                            );
                        }
                    };

                    let body = http_body_util::StreamBody::new(frame_stream);
                    let mut response = build_response(
                        Response::builder()
                            .status(StatusCode::OK)
                            .header(http::header::CONTENT_TYPE, "text/event-stream")
                            .header(http::header::CACHE_CONTROL, "no-cache")
                            .header(http::header::CONNECTION, "keep-alive"),
                        http_body_util::BodyExt::boxed(body),
                    );
                    response.headers_mut().extend(extracted_headers);
                    response
                }
                .instrument(span)
                .await
            }) as Pin<Box<dyn Future<Output = HttpResponse> + Send>>
        });

        self.routes.push(RouteEntry {
            method: method_for_pattern,
            pattern: RoutePattern::parse(&path_for_pattern),
            handler,
            guard_descriptors: self.scope.guard_descriptors.clone(),
            contract,
        });
        self.answers(ContentContract::new("text/event-stream", None))
    }

    // ── Per-Route Guard API ─────────────────────────────────────────────

    /// Internal: register one route with extra guards after those in scope.
    fn route_method_with_extra_guards<Out, E>(
        mut self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let saved_scope = self.scope.clone();
        let path = path.into();
        for registration in extra_guards {
            let route_path = path.path.clone();
            self.scope.add_guard(registration, |label| {
                HttpGuardDescriptor::route(label, route_path)
            });
        }
        let mut ingress = self.route_method(method, path, circuit);
        ingress.scope = saved_scope;
        ingress
    }

    /// Register a GET route with additional per-route Guards.
    ///
    /// Per-route Guards are combined with global Guards for this route only.
    /// Use the [`guards!`](crate::guards) macro to build the guard list.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use ranvier_http::guards;
    /// use ranvier_http::guard::{AuthGuard, IdempotencyGuard};
    ///
    /// Ranvier::http()
    ///     .guard(AuthGuard::<()>::custom(verify_jwt))  // global
    ///     .get_with_guards("/api/admin", admin_circuit, guards![
    ///         AuthGuard::<()>::bearer(vec!["admin-token".into()]),
    ///     ])
    /// ```
    pub fn get_with_guards<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_with_extra_guards(Method::GET, path, circuit, extra_guards)
    }

    /// Register a POST route with additional per-route Guards.
    ///
    /// Per-route Guards are combined with global Guards for this route only.
    /// Ideal for applying `IdempotencyGuard` to write endpoints without
    /// affecting read endpoints.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use ranvier_http::guards;
    /// use ranvier_http::guard::{AuthGuard, IdempotencyGuard};
    ///
    /// Ranvier::http()
    ///     .guard(AuthGuard::<()>::custom(verify_jwt))  // global
    ///     .post_with_guards("/api/orders", order_circuit, guards![
    ///         IdempotencyGuard::<()>::ttl_5min(),
    ///     ])
    ///     .get("/api/orders", list_circuit)  // no extra guards
    /// ```
    pub fn post_with_guards<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_with_extra_guards(Method::POST, path, circuit, extra_guards)
    }

    /// Register a PUT route with additional per-route Guards.
    pub fn put_with_guards<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_with_extra_guards(Method::PUT, path, circuit, extra_guards)
    }

    /// Register a DELETE route with additional per-route Guards.
    pub fn delete_with_guards<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_with_extra_guards(Method::DELETE, path, circuit, extra_guards)
    }

    /// Register a PATCH route with additional per-route Guards.
    pub fn patch_with_guards<Out, E>(
        self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        extra_guards: Vec<RegisteredGuard>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.route_method_with_extra_guards(Method::PATCH, path, circuit, extra_guards)
    }

    /// Set a fallback circuit for unmatched routes.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let not_found = Axon::new("NotFound").then(|_| async { "404 Not Found" });
    /// Ranvier::http()
    ///     .route("/", home)
    ///     .fallback(not_found)
    /// ```
    pub fn fallback<Out, E>(mut self, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        self.fallback = Some(Fallback::Axon(axon_handler(
            self.scope.clone(),
            ("FALLBACK".to_string(), "*".to_string()),
            circuit,
            false,
            |_| Ok(()),
            |outcome| {
                let mut response = match outcome {
                    Outcome::Next(output) => output.into_response(),
                    _ => boxed_not_found(),
                };
                *response.status_mut() = StatusCode::NOT_FOUND;
                response
            },
        )));
        self
    }

    /// Hand unmatched requests to a tower service, such as static files.
    ///
    /// It replaces an Axon set with [`fallback`](Self::fallback), and the other
    /// way round: the last one set counts. The service gets every request that
    /// no route or health endpoint matches, whatever the method; keep a prefix
    /// such as `/api` out of a single-page-app fallback in the service itself.
    /// Guards do not run for it.
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// use tower_http::services::{ServeDir, ServeFile};
    ///
    /// Ranvier::http()
    ///     .get("/api/orders", orders)
    ///     .fallback_service(ServeDir::new("dist").fallback(ServeFile::new("dist/index.html")))
    /// ```
    pub fn fallback_service<S, B>(mut self, service: S) -> Self
    where
        S: tower_service::Service<Request<Body>, Response = Response<B>>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Error: Into<BoxError>,
        S::Future: Send + 'static,
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        self.fallback = Some(Fallback::Service(Route::from_service(service)));
        self
    }

    // ── Execution ────────────────────────────────────────────────────────

    /// Run the HTTP server with required resources.
    pub async fn run(self, resources: R) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.run_with_shutdown_signal(resources, shutdown_signal())
            .await
    }

    /// Run with managed operating-system shutdown propagation.
    ///
    /// Unlike the compatibility [`run`](Self::run) path, this additive entry
    /// point cancels in-flight Axons before draining connections and owned
    /// adapter tasks.
    pub async fn run_managed(
        self,
        resources: R,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.run_with_shutdown_signal_and_token(
            resources,
            shutdown_signal(),
            CancellationToken::new(),
            true,
        )
        .await
    }

    /// Run until the caller-owned cancellation token fires.
    ///
    /// The token is also the root for every request execution, so its original
    /// structured reason reaches Axons before the server drains connections.
    pub async fn run_with_cancellation(
        self,
        resources: R,
        token: CancellationToken,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let signal_token = token.clone();
        self.run_with_shutdown_signal_and_token(
            resources,
            async move {
                signal_token.cancelled().await;
            },
            token,
            false,
        )
        .await
    }

    async fn run_with_shutdown_signal<S>(
        self,
        resources: R,
        shutdown_signal: S,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
    where
        S: Future<Output = ()> + Send,
    {
        self.run_with_shutdown_signal_and_token(
            resources,
            shutdown_signal,
            CancellationToken::new(),
            false,
        )
        .await
    }

    async fn run_with_shutdown_signal_and_token<S>(
        mut self,
        resources: R,
        shutdown_signal: S,
        root_cancellation: CancellationToken,
        cancel_on_signal: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
    where
        S: Future<Output = ()> + Send,
    {
        let addr: SocketAddr = self.addr.as_deref().unwrap_or("127.0.0.1:3000").parse()?;
        let on_start = self.on_start.take();
        let on_shutdown = self.on_shutdown.take();
        let graceful_shutdown_timeout = self.graceful_shutdown_timeout;
        #[cfg(feature = "tls")]
        let tls_config = self.tls_config.take();
        let service = self.into_raw_service_with_cancellation(resources, root_cancellation.clone());

        let listener = TcpListener::bind(addr).await?;

        // Build optional TLS acceptor
        #[cfg(feature = "tls")]
        let tls_acceptor = if let Some(tls_cfg) = tls_config {
            let acceptor = build_tls_acceptor(&tls_cfg.cert_path, &tls_cfg.key_path)?;
            tracing::info!("Ranvier HTTP Ingress listening on https://{}", addr);
            Some(acceptor)
        } else {
            tracing::info!("Ranvier HTTP Ingress listening on http://{}", addr);
            None
        };
        #[cfg(not(feature = "tls"))]
        tracing::info!("Ranvier HTTP Ingress listening on http://{}", addr);

        if let Some(callback) = on_start.as_ref() {
            callback();
        }

        tokio::pin!(shutdown_signal);
        let mut connections = tokio::task::JoinSet::new();

        loop {
            tokio::select! {
                _ = &mut shutdown_signal => {
                    if cancel_on_signal {
                        root_cancellation.cancel(CancellationReason::OperatorShutdown);
                    }
                    tracing::info!("Shutdown signal received. Draining in-flight connections.");
                    break;
                }
                accept_result = listener.accept() => {
                    let (stream, peer) = accept_result?;

                    let mut service = service.clone();
                    service.peer = Some(PeerAddr(peer));
                    #[cfg(feature = "tls")]
                    let tls_acceptor = tls_acceptor.clone();

                    connections.spawn(async move {
                        #[cfg(feature = "tls")]
                        if let Some(acceptor) = tls_acceptor {
                            match acceptor.accept(stream).await {
                                Ok(stream) => serve_connection(stream, service).await,
                                Err(err) => tracing::warn!("TLS handshake failed: {:?}", err),
                            }
                            return;
                        }
                        serve_connection(stream, service).await;
                    });
                }
                Some(join_result) = connections.join_next(), if !connections.is_empty() => {
                    if let Err(err) = join_result {
                        tracing::warn!("Connection task join error: {:?}", err);
                    }
                }
            }
        }

        let drain_deadline = tokio::time::Instant::now()
            .checked_add(graceful_shutdown_timeout)
            .unwrap_or_else(tokio::time::Instant::now);
        let _connections_timed_out =
            drain_connections_until(&mut connections, drain_deadline).await;
        let task_report = service.task_registry.drain_until(drain_deadline).await;
        if task_report.forced_aborts > 0 {
            tracing::warn!(
                forced_aborts = task_report.forced_aborts,
                "HTTP adapter child tasks exceeded the graceful shutdown budget"
            );
        }

        drop(service);
        if let Some(callback) = on_shutdown.as_ref() {
            callback();
        }

        Ok(())
    }

    /// Convert to a raw Hyper Service for integration with existing infrastructure.
    ///
    /// This is the "escape hatch" per Discussion 193:
    /// > "Raw API는 Flat API의 탈출구다."
    ///
    /// # Example
    ///
    /// ```rust,ignore
    /// let ingress = Ranvier::http()
    ///     .bind(":3000")
    ///     .route("/", circuit);
    ///
    /// let raw_service = ingress.into_raw_service();
    /// // Use raw_service with existing Hyper infrastructure
    /// ```
    pub fn into_raw_service(mut self, resources: R) -> RawIngressService<R> {
        self.add_system_routes();
        let task_registry = ManagedTaskRegistry::with_limit(self.managed_task_capacity);
        #[cfg(feature = "streaming")]
        let task_registry = task_registry.with_stream_retained(self.on_stream_retained);

        let dispatcher = Arc::new(Dispatcher {
            routes: self.routes,
            fallback: self.fallback,
            health: self.health,
            app: Arc::new(AppContext {
                resources: Arc::new(resources),
                extension_injectors: self.extension_injectors,
            }),
        });
        let service = Route::from_fn(move |request| {
            let dispatcher = dispatcher.clone();
            Box::pin(async move { Ok(dispatcher.dispatch(request).await) })
        });

        RawIngressService {
            service: self
                .layers
                .into_iter()
                .fold(service, |inner, layer| layer(inner)),
            root_cancellation: CancellationToken::new(),
            task_registry,
            peer: None,
            _resources: std::marker::PhantomData,
        }
    }

    /// Routes of [`active_intervention`](Self::active_intervention) and
    /// [`policy_registry`](Self::policy_registry).
    fn add_system_routes(&mut self) {
        let mut add = |path: &str, answer: &'static str| {
            self.routes.push(RouteEntry {
                method: Method::POST,
                pattern: RoutePattern::parse(path),
                handler: Arc::new(move |_parts, _body, _app| {
                    Box::pin(async move { (StatusCode::OK, answer).into_response() })
                }),
                guard_descriptors: self.scope.guard_descriptors.clone(),
                contract: RouteContract::internal(),
            });
        };
        if self.active_intervention {
            add("/_system/intervene/force_resume", "Intervention accepted");
        }
        if self.policy_registry.is_some() {
            add("/_system/policy/reload", "Policy registry active");
        }
    }

    /// Convert to a raw service with a caller-owned request root token.
    ///
    /// The embedding runtime remains responsible for stopping connection
    /// acceptance and calling [`RawIngressService::drain_tasks`].
    pub fn into_raw_service_with_cancellation(
        self,
        resources: R,
        token: CancellationToken,
    ) -> RawIngressService<R> {
        let mut service = self.into_raw_service(resources);
        service.root_cancellation = token;
        service
    }
}

fn boxed_not_found() -> HttpResponse {
    build_response(
        Response::builder().status(StatusCode::NOT_FOUND),
        boxed_body("Not Found"),
    )
}

fn method_not_allowed(allow: http::HeaderValue) -> Response<Body> {
    let mut response = json_error_response(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
    response.headers_mut().insert(http::header::ALLOW, allow);
    response.map(Body::new)
}

/// The answer to `HEAD` from the answer to `GET`: the same head, no body.
fn without_body(mut response: Response<Body>) -> Response<Body> {
    let length = http_body::Body::size_hint(response.body()).exact();
    if let Some(length) = length.filter(|length| *length > 0)
        && !response
            .headers()
            .contains_key(http::header::CONTENT_LENGTH)
    {
        response
            .headers_mut()
            .insert(http::header::CONTENT_LENGTH, length.into());
    }
    *response.body_mut() = Body::new(boxed_body(Bytes::new()));
    response
}

/// The innermost service: health endpoints, routes, fallback.
///
/// A `HEAD` request without a route of its own is answered by the `GET` route,
/// without the body. A path that has routes for other methods only is a `405`
/// with `Allow`, unless the fallback has an answer other than `404`.
struct Dispatcher<R> {
    routes: Vec<RouteEntry<R>>,
    fallback: Option<Fallback<R>>,
    health: HealthConfig<R>,
    app: Arc<AppContext<R>>,
}

impl<R> Dispatcher<R>
where
    R: Clone + Send + Sync + 'static,
{
    async fn dispatch(&self, mut request: Request<Body>) -> Response<Body> {
        let method = request.method().clone();
        let path = request.uri().path().to_string();
        let resources = self.app.resources.clone();
        let head = method == Method::HEAD;

        if let Some(response) =
            maybe_handle_health_request(&method, &path, &self.health, resources).await
        {
            let response = response.map(Body::new);
            return if head {
                without_body(response)
            } else {
                response
            };
        }
        let segments = path_segments(&path);
        let mut matched = find_matching_route(&self.routes, &method, &segments);
        let answers_head = head && matched.is_none();
        if answers_head {
            matched = find_matching_route(&self.routes, &Method::GET, &segments);
        }
        if let Some(entry) = matched {
            let params = entry.pattern.params(&segments);
            request.extensions_mut().insert(params);
            let response = self.handle(&entry.handler, request).await;
            return if answers_head {
                without_body(response)
            } else {
                response
            };
        }
        let response = match &self.fallback {
            Some(Fallback::Axon(handler)) => Some(self.handle(handler, request).await),
            Some(Fallback::Service(service)) => match service.run(request).await {
                Ok(response) => Some(response),
                Err(never) => match never {},
            },
            None => None,
        };
        match response {
            Some(response) if response.status() != StatusCode::NOT_FOUND => response,
            response => match allowed_methods(&self.routes, &segments) {
                Some(allow) => method_not_allowed(allow),
                None => response.unwrap_or_else(|| boxed_not_found().map(Body::new)),
            },
        }
    }

    async fn handle(&self, handler: &RouteHandler<R>, request: Request<Body>) -> Response<Body> {
        let (parts, body) = request.into_parts();
        handler(parts, body, self.app.clone()).await.map(Body::new)
    }
}

/// Serve one connection until it closes or the service is cancelled.
async fn serve_connection<I, R>(stream: I, service: RawIngressService<R>)
where
    I: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
    R: Clone + Send + Sync + 'static,
{
    let cancellation = service.root_cancellation.clone();
    // Upgrades stay possible for a fallback service that wants them.
    let connection = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    tokio::pin!(connection);
    let result = tokio::select! {
        biased;
        result = &mut connection => result,
        _ = cancellation.cancelled() => {
            connection.as_mut().graceful_shutdown();
            connection.await
        }
    };
    match result {
        Ok(()) => {}
        Err(err) if err.is_incomplete_message() && should_suppress_incomplete_message_error() => {
            tracing::debug!(
                "Connection closed before full request body was received: {:?}",
                err
            );
        }
        Err(err) if err.is_incomplete_message() => {
            tracing::warn!(
                "Connection closed before full request body was received: {:?}",
                err
            );
        }
        Err(err) => tracing::error!("Error serving connection: {:?}", err),
    }
}

async fn maybe_handle_health_request<R>(
    method: &Method,
    path: &str,
    health: &HealthConfig<R>,
    resources: Arc<R>,
) -> Option<HttpResponse>
where
    R: Clone + Send + Sync + 'static,
{
    if method != Method::GET && method != Method::HEAD {
        return None;
    }

    if let Some(liveness_path) = health.liveness_path.as_ref() {
        if path == liveness_path {
            return Some(health_json_response("liveness", true, Vec::new()));
        }
    }

    if let Some(readiness_path) = health.readiness_path.as_ref() {
        if path == readiness_path {
            let (healthy, checks) = run_named_health_checks(&health.checks, resources).await;
            return Some(health_json_response("readiness", healthy, checks));
        }
    }

    if let Some(health_path) = health.health_path.as_ref() {
        if path == health_path {
            let (healthy, checks) = run_named_health_checks(&health.checks, resources).await;
            return Some(health_json_response("health", healthy, checks));
        }
    }

    None
}

/// Percent-decodes one matched path segment, as handlers expect (`a%3Ab`
/// becomes `a:b`). A segment is kept as it arrived when it is not valid
/// percent-encoded UTF-8, or when decoding would produce a path separator
/// (`/` or a backslash), a NUL, or a dot segment (`.`, `..`): those values could
/// otherwise reach file paths unnoticed by proxies that normalise only literal
/// ones.
fn percent_decode_path_segment(segment: &str) -> String {
    match percent_decode(segment) {
        Some(value) if !value.contains(['/', '\\', '\0']) && value != "." && value != ".." => value,
        _ => segment.to_string(),
    }
}

/// Decodes every `%XX` once; `None` when the result is not UTF-8 or a `%` is
/// not followed by two hexadecimal digits.
fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let digit = |at: usize| bytes.get(at).and_then(|b| char::from(*b).to_digit(16));
            decoded.push((digit(index + 1)? * 16 + digit(index + 2)?) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

async fn run_named_health_checks<R>(
    checks: &[NamedHealthCheck<R>],
    resources: Arc<R>,
) -> (bool, Vec<HealthCheckReport>)
where
    R: Clone + Send + Sync + 'static,
{
    let mut reports = Vec::with_capacity(checks.len());
    let mut healthy = true;

    for check in checks {
        match (check.check)(resources.clone()).await {
            Ok(()) => reports.push(HealthCheckReport {
                name: check.name.clone(),
                status: "ok",
                error: None,
            }),
            Err(error) => {
                healthy = false;
                reports.push(HealthCheckReport {
                    name: check.name.clone(),
                    status: "error",
                    error: Some(error),
                });
            }
        }
    }

    (healthy, reports)
}

fn health_json_response(
    probe: &'static str,
    healthy: bool,
    checks: Vec<HealthCheckReport>,
) -> HttpResponse {
    let status_code = if healthy {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let status = if healthy { "ok" } else { "degraded" };
    let payload = HealthReport {
        status,
        probe,
        checks,
    };

    let body = serde_json::to_vec(&payload)
        .unwrap_or_else(|_| br#"{"status":"error","probe":"health"}"#.to_vec());

    build_response(
        Response::builder()
            .status(status_code)
            .header(http::header::CONTENT_TYPE, "application/json"),
        boxed_body(body),
    )
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(err) => {
                tracing::warn!("Failed to install SIGTERM handler: {:?}", err);
                if let Err(ctrl_c_err) = tokio::signal::ctrl_c().await {
                    tracing::warn!("Failed to listen for Ctrl+C: {:?}", ctrl_c_err);
                }
            }
        }
    }

    #[cfg(not(unix))]
    {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!("Failed to listen for Ctrl+C: {:?}", err);
        }
    }
}

async fn drain_connections_until(
    connections: &mut tokio::task::JoinSet<()>,
    deadline: tokio::time::Instant,
) -> bool {
    if connections.is_empty() {
        return false;
    }

    let drain_result = tokio::time::timeout_at(deadline, async {
        while let Some(join_result) = connections.join_next().await {
            if let Err(err) = join_result {
                tracing::warn!("Connection task join error during shutdown: {:?}", err);
            }
        }
    })
    .await;

    if drain_result.is_err() {
        let forced_aborts = connections.len();
        tracing::warn!(
            forced_aborts,
            "Graceful shutdown deadline reached. Aborting remaining connections."
        );
        connections.abort_all();
        while let Some(join_result) = connections.join_next().await {
            if let Err(err) = join_result {
                tracing::warn!("Connection task abort join error: {:?}", err);
            }
        }
        true
    } else {
        false
    }
}

/// Build a TLS acceptor from PEM certificate and key files.
#[cfg(feature = "tls")]
fn build_tls_acceptor(
    cert_path: &str,
    key_path: &str,
) -> Result<tokio_rustls::TlsAcceptor, Box<dyn std::error::Error + Send + Sync>> {
    use rustls::ServerConfig;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    use tokio_rustls::TlsAcceptor;

    let cert_chain: Vec<_> = CertificateDer::pem_file_iter(cert_path)
        .map_err(|e| format!("Failed to open certificate file '{}': {}", cert_path, e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("Failed to parse certificate PEM: {}", e))?;

    let key = PrivateKeyDer::from_pem_file(key_path)
        .map_err(|e| format!("Failed to parse private key PEM '{}': {}", key_path, e))?;

    let provider = rustls::crypto::aws_lc_rs::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol version configuration error: {}", e))?
        .with_no_client_auth()
        .with_single_cert(cert_chain, key)
        .map_err(|e| format!("TLS configuration error: {}", e))?;

    Ok(TlsAcceptor::from(Arc::new(config)))
}

impl<R> Default for HttpIngress<R>
where
    R: Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self::new()
    }
}

/// The assembled ingress as a hyper and tower service, for an embedding server.
///
/// Built with [`HttpIngress::into_raw_service`]. It takes any request body of
/// `Bytes` frames and answers with [`Body`].
#[derive(Clone)]
pub struct RawIngressService<R> {
    service: Route,
    root_cancellation: CancellationToken,
    task_registry: ManagedTaskRegistry,
    /// Set on the clone that serves one connection.
    peer: Option<PeerAddr>,
    _resources: std::marker::PhantomData<fn() -> R>,
}

impl<R> RawIngressService<R> {
    /// The execution token and the task owner are set outside every layer, so
    /// that layers such as the cooperative timeout can narrow the token.
    ///
    /// A request that comes from an outer ingress (this one is its fallback
    /// service) keeps the token and the owner of that ingress, so the outer
    /// timeout, shutdown and drain reach the inner routes.
    fn handle<B>(&self, request: Request<B>) -> RouteFuture
    where
        B: http_body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxError>,
    {
        let mut request = request.map(Body::new);
        let extensions = request.extensions_mut();
        if let Some(peer) = self.peer {
            extensions.insert(peer);
        }
        if extensions.get::<RequestCancellationToken>().is_none() {
            extensions.insert(RequestCancellationToken(
                self.root_cancellation.child_token(),
            ));
            #[cfg(feature = "streaming")]
            extensions.insert(RequestTaskOwner(self.task_registry.clone()));
        }
        self.service.run(request)
    }

    /// Return the root token owned by this raw service.
    ///
    /// The embedding runtime may cancel it to propagate shutdown or another
    /// structured reason into requests. Connection and task draining remain
    /// the embedding runtime's responsibility.
    pub fn cancellation_token(&self) -> CancellationToken {
        self.root_cancellation.clone()
    }

    /// Replace the request root token for this raw-service instance.
    pub fn with_cancellation_token(mut self, token: CancellationToken) -> Self {
        self.root_cancellation = token;
        self
    }

    /// Drain adapter-owned SSE tasks within `timeout`.
    ///
    /// The embedding runtime should stop routing new requests and cancel the
    /// root token before calling this method. Connection ownership remains
    /// outside the raw service. Calling drain permanently closes managed task
    /// admission on this service and its clones; reuse requires a new service.
    pub async fn drain_tasks(&self, timeout: Duration) -> HttpTaskDrainReport {
        let deadline = tokio::time::Instant::now()
            .checked_add(timeout)
            .unwrap_or_else(tokio::time::Instant::now);
        self.task_registry.drain_until(deadline).await
    }
}

impl<R, B> hyper::service::Service<Request<B>> for RawIngressService<R>
where
    B: http_body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn call(&self, request: Request<B>) -> Self::Future {
        self.handle(request)
    }
}

impl<R, B> tower_service::Service<Request<B>> for RawIngressService<R>
where
    B: http_body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<BoxError>,
{
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        self.handle(request)
    }
}

// ── Route Group ──────────────────────────────────────────────────────

/// Route group builder for organizing routes with shared prefix and guards.
///
/// Created via [`HttpIngress::group`]. Supports all routing methods from
/// `HttpIngress` with automatic path prefixing and guard inheritance.
///
/// # Nesting
///
/// Groups can be nested without a framework-imposed depth limit. Prefixes and
/// guards compose in declaration order at every level.
///
/// # Example
///
/// ```rust,ignore
/// Ranvier::http()
///     .group("/api", |g| g
///         .guard(RbacGuard::authenticated(&jwt_secret))
///         .get_json_out("/departments", Axon::simple::<String>("dept-list").then(ListDepts))
///         .group("/admin", |a| a
///             .guard(RbacGuard::require_role(&jwt_secret, "admin"))
///             .post_typed_json_out("/users", Axon::typed::<CreateUser, String>("user-create").then(CreateUser))
///         )
///     )
/// ```
pub struct RouteGroup<R = ()> {
    ingress: HttpIngress<R>,
    prefix: String,
}

impl<R> RouteGroup<R>
where
    R: Clone + Send + Sync + 'static,
{
    fn prefixed(&self, path: impl Into<RouteSpec>) -> RouteSpec {
        path.into().under(&self.prefix)
    }

    /// Add a guard to all routes in this group.
    pub fn guard(mut self, guard: impl GuardIntegration) -> Self {
        let prefix = self.prefix.clone();
        self.ingress
            .scope
            .add_guard(register_guard(guard), |label| {
                HttpGuardDescriptor::group(label, prefix)
            });
        self
    }

    /// Create a nested sub-group with an additional prefix.
    ///
    /// Nested group guards are scoped: they apply only to routes inside the
    /// sub-group and are removed when the sub-group closure returns.
    ///
    pub fn group(self, prefix: &str, f: impl FnOnce(RouteGroup<R>) -> RouteGroup<R>) -> Self {
        let my_prefix = self.prefix;
        let ingress = self.ingress;

        let saved_scope = ingress.scope.clone();
        let nested = f(RouteGroup {
            ingress,
            prefix: format!("{}{}", my_prefix, prefix),
        });
        let mut ingress = nested.ingress;
        ingress.scope = saved_scope;

        RouteGroup {
            ingress,
            prefix: my_prefix,
        }
    }

    // ── Routes with a custom error mapping ──

    /// [`HttpIngress::route_method_with_error`] under the group prefix.
    pub fn route_method_with_error<Out, E, H>(
        mut self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self
            .ingress
            .route_method_with_error(method, full, circuit, error_handler);
        self
    }

    /// [`HttpIngress::route_method_typed_with_error`] under the group prefix.
    pub fn route_method_typed_with_error<T, Out, E, H>(
        mut self,
        method: Method,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
        error_handler: H,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
        H: Fn(&E) -> HttpResponse + Send + Sync + 'static,
    {
        let full = self.prefixed(path);
        self.ingress =
            self.ingress
                .route_method_typed_with_error(method, full, circuit, error_handler);
        self
    }

    // ── Bodyless routes with JSON auto-serialization ──

    /// GET route with JSON response. Path is prefixed with the group prefix.
    pub fn get_json_out<Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.get_json_out(full, circuit);
        self
    }

    /// POST route (bodyless) with JSON response.
    pub fn post_json_out<Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.post_json_out(full, circuit);
        self
    }

    /// DELETE route with JSON response.
    pub fn delete_json_out<Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.delete_json_out(full, circuit);
        self
    }

    // ── Typed body + JSON auto-serialization ──

    /// POST with typed JSON body and JSON response.
    pub fn post_typed_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.post_typed_json_out(full, circuit);
        self
    }

    /// PUT with typed JSON body and JSON response.
    pub fn put_typed_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.put_typed_json_out(full, circuit);
        self
    }

    /// PATCH with typed JSON body and JSON response.
    pub fn patch_typed_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned + Send + Sync + Serialize + schemars::JsonSchema + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.patch_typed_json_out(full, circuit);
        self
    }

    /// POST with validated typed JSON body and JSON response.
    ///
    /// This forwards to [`HttpIngress::post_validated_json_out`] after applying
    /// the group prefix.
    #[cfg(feature = "validation")]
    pub fn post_validated_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.post_validated_json_out(full, circuit);
        self
    }

    /// PUT with validated typed JSON body and JSON response.
    #[cfg(feature = "validation")]
    pub fn put_validated_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.put_validated_json_out(full, circuit);
        self
    }

    /// PATCH with validated typed JSON body and JSON response.
    #[cfg(feature = "validation")]
    pub fn patch_validated_json_out<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + Serialize
            + schemars::JsonSchema
            + validator::Validate
            + 'static,
        Out: Send + Sync + Serialize + serde::de::DeserializeOwned + schemars::JsonSchema + 'static,
        E: Send + Sync + Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.patch_validated_json_out(full, circuit);
        self
    }

    // ── Basic routes (IntoResponse) ──

    /// GET route with IntoResponse output.
    pub fn get<Out, E>(mut self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.get(full, circuit);
        self
    }

    /// POST route (bodyless) with IntoResponse output.
    pub fn post<Out, E>(mut self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.post(full, circuit);
        self
    }

    /// PUT route (bodyless) with IntoResponse output.
    pub fn put<Out, E>(mut self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.put(full, circuit);
        self
    }

    /// PATCH route (bodyless) with IntoResponse output.
    pub fn patch<Out, E>(mut self, path: impl Into<RouteSpec>, circuit: Axon<(), Out, E, R>) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.patch(full, circuit);
        self
    }

    /// DELETE route with IntoResponse output.
    pub fn delete<Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<(), Out, E, R>,
    ) -> Self
    where
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.delete(full, circuit);
        self
    }

    // ── Typed body routes (IntoResponse) ──

    /// POST with typed JSON body and IntoResponse output.
    pub fn post_typed<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.post_typed(full, circuit);
        self
    }

    /// PUT with typed JSON body and IntoResponse output.
    pub fn put_typed<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.put_typed(full, circuit);
        self
    }

    /// PATCH with typed JSON body and IntoResponse output.
    pub fn patch_typed<T, Out, E>(
        mut self,
        path: impl Into<RouteSpec>,
        circuit: Axon<T, Out, E, R>,
    ) -> Self
    where
        T: serde::de::DeserializeOwned
            + Send
            + Sync
            + serde::Serialize
            + schemars::JsonSchema
            + 'static,
        Out: IntoResponse + Send + Sync + serde::Serialize + serde::de::DeserializeOwned + 'static,
        E: Send + Sync + serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug + 'static,
    {
        let full = self.prefixed(path);
        self.ingress = self.ingress.patch_typed(full, circuit);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn drain_connections(
        connections: &mut tokio::task::JoinSet<()>,
        graceful_shutdown_timeout: Duration,
    ) -> bool {
        let deadline = tokio::time::Instant::now()
            .checked_add(graceful_shutdown_timeout)
            .unwrap_or_else(tokio::time::Instant::now);
        drain_connections_until(connections, deadline).await
    }
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Production admission path: reserve a slot, then hand it the task.
    /// Rejection returns the unpolled future to the caller.
    #[cfg(feature = "streaming")]
    async fn start_managed<F>(registry: &ManagedTaskRegistry, future: F) -> Result<(), F>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        match registry.reserve().await {
            Ok(reservation) => {
                if reservation.start(future).is_err() {
                    panic!("reserved slot dropped its receiver before start");
                }
                Ok(())
            }
            Err(_) => Err(future),
        }
    }

    /// Run the handler of the first route, without the service around it.
    #[cfg(feature = "streaming")]
    async fn call_first_route(app: &HttpIngress<()>, parts: http::request::Parts) -> HttpResponse {
        let context = Arc::new(AppContext {
            resources: Arc::new(()),
            extension_injectors: Vec::new(),
        });
        (app.routes[0].handler)(parts, Body::empty(), context).await
    }

    async fn connect_with_retry(addr: std::net::SocketAddr) -> tokio::net::TcpStream {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);

        loop {
            match tokio::net::TcpStream::connect(addr).await {
                Ok(stream) => return stream,
                Err(error) => {
                    if tokio::time::Instant::now() >= deadline {
                        panic!("connect server: {error}");
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
        }
    }

    #[cfg(feature = "tls")]
    #[test]
    fn tls_acceptor_loads_certificate_and_private_key_pem() {
        use std::fs;
        let directory = tempfile::tempdir().expect("create TLS fixture directory");
        let certificate_path = directory.path().join("certificate.pem");
        let private_key_path = directory.path().join("private-key.pem");
        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate TLS fixture");
        fs::write(&certificate_path, generated.cert.pem()).expect("write certificate fixture");
        fs::write(&private_key_path, generated.signing_key.serialize_pem())
            .expect("write private key fixture");

        let result = build_tls_acceptor(
            certificate_path
                .to_str()
                .expect("certificate path is UTF-8"),
            private_key_path
                .to_str()
                .expect("private key path is UTF-8"),
        );

        if let Err(error) = result {
            panic!("valid PEM pair should load: {error}");
        }
    }

    #[cfg(feature = "tls")]
    #[test]
    fn tls_acceptor_rejects_invalid_private_key_pem() {
        use std::fs;
        let directory = tempfile::tempdir().expect("create TLS fixture directory");
        let certificate_path = directory.path().join("certificate.pem");
        let private_key_path = directory.path().join("private-key.pem");
        let generated = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])
            .expect("generate TLS fixture");
        fs::write(&certificate_path, generated.cert.pem()).expect("write certificate fixture");
        fs::write(&private_key_path, "not a PEM private key")
            .expect("write invalid private key fixture");

        let result = build_tls_acceptor(
            certificate_path
                .to_str()
                .expect("certificate path is UTF-8"),
            private_key_path
                .to_str()
                .expect("private key path is UTF-8"),
        );

        assert!(result.is_err(), "invalid private key must be rejected");
    }

    /// The parameters of `path` if `pattern` matches it.
    fn match_path(pattern: &str, path: &str) -> Option<PathParams> {
        let pattern = RoutePattern::parse(pattern);
        let path = path_segments(path);
        pattern.matches(&path).then(|| pattern.params(&path))
    }

    #[test]
    fn route_pattern_matches_static_path() {
        let params = match_path("/orders/list", "/orders/list").expect("should match");
        assert!(params.into_inner().is_empty());
        assert!(match_path("/", "/").is_some());
    }

    #[test]
    fn route_pattern_matches_param_segments() {
        let params = match_path("/orders/:id/items/:item_id", "/orders/42/items/sku-123")
            .expect("should match");
        assert_eq!(params.get("id"), Some("42"));
        assert_eq!(params.get("item_id"), Some("sku-123"));
    }

    #[test]
    fn route_pattern_matches_wildcard_segment() {
        let params =
            match_path("/assets/*path", "/assets/css/theme/light.css").expect("should match");
        assert_eq!(params.get("path"), Some("css/theme/light.css"));
        let params = match_path("/assets/*path", "/assets").expect("the rest may be empty");
        assert_eq!(params.get("path"), Some(""));
    }

    #[test]
    fn route_pattern_rejects_non_matching_path() {
        for (pattern, path) in [
            ("/orders/:id", "/users/42"),
            ("/orders/:id", "/orders"),
            ("/orders/:id", "/orders/42/items"),
            ("/orders", "/orders/42"),
            ("/orders/42", "/orders"),
            ("/", "/orders"),
            ("/assets/*path", "/orders/42"),
            // Nothing can follow the segment that takes the rest.
            ("/assets/*path/info", "/assets/a/info"),
        ] {
            assert!(match_path(pattern, path).is_none(), "{pattern} {path}");
        }
    }

    #[test]
    fn graceful_shutdown_timeout_defaults_to_30_seconds() {
        let ingress = HttpIngress::<()>::new();
        assert_eq!(ingress.graceful_shutdown_timeout, Duration::from_secs(30));
        assert!(ingress.layers.is_empty());
        assert!(ingress.scope.bus_injectors.is_empty());
        assert!(ingress.on_start.is_none());
        assert!(ingress.on_shutdown.is_none());
    }

    #[test]
    fn timeout_layer_registers_builtin_middleware() {
        let ingress = HttpIngress::<()>::new().timeout_layer(Duration::from_secs(1));
        assert_eq!(ingress.layers.len(), 1);
    }

    #[test]
    fn bus_injector_registration_adds_hook() {
        let ingress = HttpIngress::<()>::new().bus_injector(|_req, bus| {
            bus.insert("ok".to_string());
        });
        assert_eq!(ingress.scope.bus_injectors.len(), 1);
    }

    #[test]
    fn route_descriptors_export_http_and_health_paths() {
        let ingress = HttpIngress::<()>::new()
            .get("/orders/:id", Axon::<(), (), String, ()>::new("OrderById"))
            .health_endpoint("/healthz")
            .readiness_liveness("/readyz", "/livez");

        let descriptors = ingress.route_descriptors();

        assert!(
            descriptors
                .iter()
                .any(|descriptor| descriptor.method() == Method::GET
                    && descriptor.path_pattern() == "/orders/:id")
        );
        assert!(
            descriptors
                .iter()
                .any(|descriptor| descriptor.method() == Method::GET
                    && descriptor.path_pattern() == "/healthz")
        );
        assert!(
            descriptors
                .iter()
                .any(|descriptor| descriptor.method() == Method::GET
                    && descriptor.path_pattern() == "/readyz")
        );
        assert!(
            descriptors
                .iter()
                .any(|descriptor| descriptor.method() == Method::GET
                    && descriptor.path_pattern() == "/livez")
        );
    }

    #[tokio::test]
    async fn lifecycle_hooks_fire_on_start_and_shutdown() {
        let started = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));

        let started_flag = started.clone();
        let shutdown_flag = shutdown.clone();

        let ingress = HttpIngress::<()>::new()
            .bind("127.0.0.1:0")
            .on_start(move || {
                started_flag.store(true, Ordering::SeqCst);
            })
            .on_shutdown(move || {
                shutdown_flag.store(true, Ordering::SeqCst);
            })
            .graceful_shutdown(Duration::from_millis(50));

        ingress
            .run_with_shutdown_signal((), async {
                tokio::time::sleep(Duration::from_millis(20)).await;
            })
            .await
            .expect("server should exit gracefully");

        assert!(started.load(Ordering::SeqCst));
        assert!(shutdown.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn graceful_shutdown_drains_in_flight_requests_before_exit() {
        #[derive(Clone)]
        struct SlowDrainRoute;

        #[async_trait]
        impl Transition<(), String> for SlowDrainRoute {
            type Error = String;
            type Resources = ();

            async fn run(
                &self,
                _state: (),
                _resources: &Self::Resources,
                _bus: &mut Bus,
            ) -> Outcome<String, Self::Error> {
                tokio::time::sleep(Duration::from_millis(120)).await;
                Outcome::next("drained-ok".to_string())
            }
        }

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe");
        let addr = probe.local_addr().expect("local addr");
        drop(probe);

        let ingress = HttpIngress::<()>::new()
            .bind(addr.to_string())
            .graceful_shutdown(Duration::from_millis(500))
            .get(
                "/drain",
                Axon::<(), (), String, ()>::new("SlowDrain").then(SlowDrainRoute),
            );

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            ingress
                .run_with_shutdown_signal((), async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        let mut stream = connect_with_retry(addr).await;
        stream
            .write_all(b"GET /drain HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("write request");

        tokio::time::sleep(Duration::from_millis(20)).await;
        let _ = shutdown_tx.send(());

        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read response");
        let response = String::from_utf8_lossy(&buf);
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.contains("drained-ok"), "{response}");

        server
            .await
            .expect("server join")
            .expect("server shutdown should succeed");
    }

    #[test]
    fn path_parameters_are_percent_decoded() {
        let params =
            match_path("/items/:id/*rest", "/items/run%3A42%20a/x%2Fy/z").expect("route matches");
        assert_eq!(params.get("id"), Some("run:42 a"));
        // An encoded separator is not decoded: it stays distinguishable.
        assert_eq!(params.get("rest"), Some("x%2Fy/z"));
        for unsafe_segment in ["a%2Fb", "a%5Cb", "a%00b", "%2E%2E", "%2e", "."] {
            assert_eq!(percent_decode_path_segment(unsafe_segment), unsafe_segment);
        }
        // Invalid encodings are kept as they arrived.
        assert_eq!(percent_decode_path_segment("100%"), "100%");
        assert_eq!(percent_decode_path_segment("%zz"), "%zz");
        assert_eq!(percent_decode_path_segment("%ff"), "%ff");
        assert_eq!(percent_decode_path_segment("%+1"), "%+1");
        assert_eq!(percent_decode_path_segment("plain"), "plain");
    }

    #[test]
    fn path_parameters_keep_the_value_as_it_arrived() {
        let read = |path: &str| {
            let params = match_path("/items/:id/*rest", path).expect("route matches");
            ["id", "rest"].map(|name| {
                (
                    params.get(name).unwrap().to_string(),
                    params.raw(name).unwrap().to_string(),
                    params.decoded(name).unwrap(),
                )
            })
        };
        let of = |get: &str, raw: &str, decoded: &str| {
            (get.to_string(), raw.to_string(), decoded.to_string())
        };
        assert_eq!(
            read("/items/a%2Fb/x%20y/z"),
            [of("a%2Fb", "a%2Fb", "a/b"), of("x y/z", "x%20y/z", "x y/z")]
        );
        // Encoded twice: `get` cannot tell it from the one above.
        assert_eq!(
            read("/items/a%252Fb/plain"),
            [
                of("a%2Fb", "a%252Fb", "a%2Fb"),
                of("plain", "plain", "plain")
            ]
        );
        assert_eq!(read("/items/100%/%ff")[0], of("100%", "100%", "100%"));

        let made = PathParams::new(HashMap::from([("id".to_string(), "a%2Fb".to_string())]));
        assert_eq!(made.raw("id"), Some("a%2Fb"));
        assert_eq!(made.decoded("id").as_deref(), Some("a/b"));
        assert_eq!(made.raw("other"), None);
        assert_eq!(made.decoded("other"), None);
    }

    #[tokio::test]
    async fn drain_connections_completes_before_timeout() {
        let mut connections = tokio::task::JoinSet::new();
        connections.spawn(async {
            tokio::time::sleep(Duration::from_millis(20)).await;
        });

        let timed_out = drain_connections(&mut connections, Duration::from_secs(30)).await;
        assert!(!timed_out);
        assert!(connections.is_empty());
    }

    #[tokio::test]
    async fn drain_connections_times_out_and_aborts() {
        let mut connections = tokio::task::JoinSet::new();
        connections.spawn(async {
            tokio::time::sleep(Duration::from_secs(10)).await;
        });

        let timed_out = drain_connections(&mut connections, Duration::from_millis(10)).await;
        assert!(timed_out);
        assert!(connections.is_empty());
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_registry_aborts_stuck_child_at_shared_deadline() {
        let registry = ManagedTaskRegistry::default();
        assert!(
            start_managed(&registry, async { std::future::pending::<()>().await })
                .await
                .is_ok()
        );
        let deadline = tokio::time::Instant::now() + Duration::from_millis(10);
        let report = registry.drain_until(deadline).await;
        assert_eq!(report.forced_aborts, 1);
        assert!(registry.tasks.lock().await.is_empty());
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_registration_queued_during_drain_is_not_lost() {
        let registry = ManagedTaskRegistry::default();
        let release = Arc::new(tokio::sync::Notify::new());
        let wait = release.clone();
        assert!(
            start_managed(&registry, async move { wait.notified().await })
                .await
                .is_ok()
        );
        let draining = registry.clone();
        let drain = tokio::spawn(async move {
            draining
                .drain_until(tokio::time::Instant::now() + Duration::from_secs(3))
                .await
        });
        // Observe the actual registry lock held by drain, not elapsed time.
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                if registry.tasks.try_lock().is_err() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let mut late = Box::pin(start_managed(&registry, std::future::pending::<()>()));
        assert!(
            matches!(
                futures_util::poll!(&mut late),
                std::task::Poll::Ready(Err(_))
            ),
            "draining registry must reject without waiting"
        );
        release.notify_one();
        let report = tokio::time::timeout(Duration::from_secs(4), drain)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(report.forced_aborts, 0);

        let mut tasks = registry.tasks.lock().await;
        let remaining = tasks.len();
        // Fixture owns and always terminates the synthetic task before asserting.
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
        assert_eq!(
            remaining, 0,
            "drain returned success before a queued task registered"
        );
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_closed_admission_does_not_wait_for_drain_lock() {
        let registry = ManagedTaskRegistry::default();
        let _held = registry.tasks.lock().await;
        registry
            .closed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut attempt = Box::pin(start_managed(&registry, std::future::pending::<()>()));
        assert!(
            matches!(
                futures_util::poll!(&mut attempt),
                std::task::Poll::Ready(Err(_))
            ),
            "known closed admission must return ownership without awaiting the held drain lock"
        );
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_admission_rechecks_closure_after_waiting() {
        let registry = ManagedTaskRegistry::default();
        let held = registry.tasks.lock().await;
        let mut attempt = Box::pin(start_managed(&registry, std::future::pending::<()>()));
        assert!(futures_util::poll!(&mut attempt).is_pending());
        registry
            .closed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        drop(held);
        assert!(
            attempt.await.is_err(),
            "closure during lock wait must reject ownership"
        );
        assert!(registry.tasks.lock().await.is_empty());
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_rejection_returns_unpolled_future_ownership() {
        struct DropProbe(Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for DropProbe {
            fn drop(&mut self) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let registry = ManagedTaskRegistry::default();
        assert_eq!(
            registry
                .drain_until(tokio::time::Instant::now())
                .await
                .forced_aborts,
            0
        );
        let drops = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let probe = DropProbe(drops.clone());
        let future = async move {
            let _probe = probe;
            std::future::pending::<()>().await;
        };
        let Err(rejected) = start_managed(&registry, future).await else {
            panic!("closed admission accepted task")
        };
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 0);
        drop(rejected);
        assert_eq!(drops.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(registry.tasks.lock().await.is_empty());
        assert_eq!(
            registry
                .drain_until(tokio::time::Instant::now())
                .await
                .forced_aborts,
            0
        );
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_closed_response_is_explicit_and_not_cacheable() {
        for reconciliation in [false, true] {
            let response = task_admission_closed_response(reconciliation);
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], "managed_task_admission_closed");
            assert_eq!(body["reconciliation_required"], reconciliation);
        }
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_closed_sse_route_rejects_before_user_callbacks() {
        #[derive(Clone)]
        struct Init;
        #[async_trait::async_trait]
        impl ranvier_core::streaming::StreamingTransition<()> for Init {
            type Item = String;
            type Error = String;
            type Resources = ();
            async fn run_stream(
                &self,
                _: (),
                _: &(),
                _: &mut Bus,
            ) -> Result<Pin<Box<dyn futures_util::Stream<Item = String> + Send>>, String>
            {
                panic!("closed route must not initialize")
            }
        }
        let callbacks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = callbacks.clone();
        let app = Ranvier::http::<()>()
            .bus_injector(move |_, _| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
            .post_sse(
                "/closed",
                Axon::<(), (), String>::start("closed-route").then_stream(Init),
            );
        let registry = ManagedTaskRegistry::default();
        registry.drain_until(tokio::time::Instant::now()).await;
        let (mut parts, _) = Request::builder()
            .method("POST")
            .uri("/closed")
            .body(())
            .unwrap()
            .into_parts();
        parts.extensions.insert(RequestTaskOwner(registry.clone()));
        let response = call_first_route(&app, parts).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["reconciliation_required"], false);
        assert_eq!(
            callbacks.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "closed task admission must precede user injectors"
        );
        assert!(registry.tasks.lock().await.is_empty());
    }

    /// Fixtures for supervised SSE routes (P4-3).
    #[cfg(feature = "streaming")]
    mod supervised_sse {
        use super::*;
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Clone)]
        pub(super) struct Effect(pub Arc<AtomicUsize>);
        #[async_trait::async_trait]
        impl Transition<(), ()> for Effect {
            type Error = String;
            type Resources = ();
            async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<(), String> {
                self.0.fetch_add(1, Ordering::SeqCst);
                Outcome::Next(())
            }
        }
        #[derive(Clone)]
        pub(super) struct Undo {
            pub calls: Arc<AtomicUsize>,
            pub fail: bool,
        }
        #[async_trait::async_trait]
        impl Transition<(), ()> for Undo {
            type Error = String;
            type Resources = ();
            async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<(), String> {
                self.calls.fetch_add(1, Ordering::SeqCst);
                if self.fail {
                    Outcome::Fault("undo failed".into())
                } else {
                    Outcome::Next(())
                }
            }
        }
        /// Item whose JSON encoding always fails.
        pub(super) struct Unencodable;
        impl serde::Serialize for Unencodable {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("unencodable"))
            }
        }
        #[derive(Clone)]
        pub(super) enum Source {
            Finite,
            FirstThenPending,
        }
        #[async_trait::async_trait]
        impl ranvier_core::streaming::StreamingTransition<()> for Source {
            type Item = String;
            type Error = String;
            type Resources = ();
            async fn run_stream(
                &self,
                _: (),
                _: &(),
                _: &mut Bus,
            ) -> Result<Pin<Box<dyn futures_util::Stream<Item = String> + Send>>, String>
            {
                Ok(match self {
                    Self::Finite => Box::pin(futures_util::stream::iter([
                        "a".to_string(),
                        "b".to_string(),
                    ])),
                    Self::FirstThenPending => Box::pin(futures_util::StreamExt::chain(
                        futures_util::stream::iter(["first".to_string()]),
                        futures_util::stream::pending(),
                    )),
                })
            }
        }
        #[derive(Clone)]
        pub(super) struct UnencodableSource;
        #[async_trait::async_trait]
        impl ranvier_core::streaming::StreamingTransition<()> for UnencodableSource {
            type Item = Unencodable;
            type Error = String;
            type Resources = ();
            async fn run_stream(
                &self,
                _: (),
                _: &(),
                _: &mut Bus,
            ) -> Result<Pin<Box<dyn futures_util::Stream<Item = Unencodable> + Send>>, String>
            {
                Ok(Box::pin(futures_util::StreamExt::chain(
                    futures_util::stream::iter([Unencodable]),
                    futures_util::stream::pending(),
                )))
            }
        }
        pub(super) fn prefix(effects: &Arc<AtomicUsize>, undo: Undo) -> Axon<(), (), String> {
            Axon::<(), (), String>::start("supervised-sse")
                .then_compensated(Effect(effects.clone()), undo)
                .with_saga_policy(ranvier_core::saga::SagaPolicy::Enabled)
        }
        pub(super) async fn call(
            app: &HttpIngress<()>,
            registry: &ManagedTaskRegistry,
        ) -> HttpResponse {
            let (mut parts, _) = Request::builder()
                .method("POST")
                .uri("/s")
                .body(())
                .unwrap()
                .into_parts();
            parts.extensions.insert(RequestTaskOwner(registry.clone()));
            call_first_route(app, parts).await
        }
        pub(super) async fn body_text(response: HttpResponse) -> String {
            let bytes =
                tokio::time::timeout(Duration::from_secs(5), response.into_body().collect())
                    .await
                    .expect("SSE body did not end")
                    .unwrap()
                    .to_bytes();
            String::from_utf8(bytes.to_vec()).unwrap()
        }
        pub(super) async fn wait_for(counter: &AtomicUsize, value: usize) {
            tokio::time::timeout(Duration::from_secs(5), async {
                while counter.load(Ordering::SeqCst) < value {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("counter did not reach the expected value");
        }
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn supervised_sse_completion_sends_done_without_compensation_and_frees_custody() {
        use std::sync::atomic::Ordering;
        use supervised_sse::*;
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_stream(Source::Finite),
        );
        // One custody slot: a stream that kept its custody would refuse the next.
        let registry = ManagedTaskRegistry::with_limit(1);
        for round in 1..=2 {
            let response = call(&app, &registry).await;
            assert_eq!(response.status(), StatusCode::OK);
            let text = body_text(response).await;
            assert!(
                text.contains("data: \"a\"") && text.contains("data: \"b\""),
                "{text}"
            );
            assert!(text.ends_with("data: [DONE]\n\n"), "{text}");
            assert_eq!(effects.load(Ordering::SeqCst), round);
            // The producer task releases custody after the final frame.
            tokio::time::timeout(Duration::from_secs(5), async {
                while registry.streams.reserve().is_err() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("completed stream kept its custody");
        }
        assert_eq!(
            undos.load(Ordering::SeqCst),
            0,
            "success runs no compensation"
        );
        let report = registry
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(2))
            .await;
        assert_eq!((report.streams_retained, report.streams_unsettled), (0, 0));
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn supervised_sse_disconnect_runs_prefix_compensation() {
        use supervised_sse::*;
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_stream(Source::FirstThenPending),
        );
        let registry = ManagedTaskRegistry::with_limit(1);
        let response = call(&app, &registry).await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        let first = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(
            std::str::from_utf8(first.data_ref().unwrap())
                .unwrap()
                .contains("first")
        );
        // The source is still Pending; dropping the body is the disconnect.
        drop(body);
        wait_for(&undos, 1).await;
        tokio::time::timeout(Duration::from_secs(5), async {
            while registry.streams.reserve().is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("compensated stream kept its custody");
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn supervised_sse_timeout_compensates_and_never_announces_done() {
        use supervised_sse::*;
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let timeout = ranvier_core::streaming::StreamTimeoutConfig {
            idle: Some(Duration::from_millis(100)),
            ..Default::default()
        };
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_stream_with_timeout(Source::FirstThenPending, timeout),
        );
        let registry = ManagedTaskRegistry::with_limit(1);
        let text = body_text(call(&app, &registry).await).await;
        assert!(text.contains("first"), "{text}");
        assert!(
            text.ends_with("event: error\ndata: {\"code\":\"stream_timeout\"}\n\n"),
            "{text}"
        );
        assert!(!text.contains("[DONE]"));
        wait_for(&undos, 1).await;
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn supervised_sse_encoding_failure_cancels_and_compensates() {
        use supervised_sse::*;
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_stream(UnencodableSource),
        );
        let registry = ManagedTaskRegistry::with_limit(1);
        let text = body_text(call(&app, &registry).await).await;
        assert!(text.contains("\"code\":\"serialize_error\""), "{text}");
        assert!(!text.contains("[DONE]"));
        wait_for(&undos, 1).await;
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn supervised_sse_incomplete_cleanup_keeps_custody_refuses_before_effects_and_drains() {
        use std::sync::atomic::Ordering;
        use supervised_sse::*;
        let effects = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let undos = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let timeout = ranvier_core::streaming::StreamTimeoutConfig {
            idle: Some(Duration::from_millis(100)),
            ..Default::default()
        };
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: true,
                },
            )
            .then_stream_with_timeout(Source::FirstThenPending, timeout),
        );
        let retained = Arc::new(std::sync::Mutex::new(Vec::<RetainedStream>::new()));
        let sink = retained.clone();
        let registry = ManagedTaskRegistry::with_limit(1).with_stream_retained(Some(Arc::new(
            move |stream: RetainedStream| sink.lock().unwrap().push(stream),
        )));
        let text = body_text(call(&app, &registry).await).await;
        assert!(text.contains("stream_timeout"), "{text}");
        wait_for(&undos, 1).await;
        // The failed compensation keeps the stream for recovery review. Its
        // custody slot stays taken, so the next request is refused first.
        // Retry only while the first producer task still holds its task slot.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let response = call(&app, &registry).await;
                assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                if body["code"] == "stream_recovery_capacity_exhausted" {
                    assert_eq!(body["reconciliation_required"], false);
                    break;
                }
                assert_eq!(body["code"], "managed_task_capacity_exhausted");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("retained stream did not hold its custody slot");
        assert_eq!(effects.load(Ordering::SeqCst), 1, "refused before effects");
        let report = registry
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(2))
            .await;
        assert_eq!(report.forced_aborts, 0);
        assert_eq!((report.streams_retained, report.streams_unsettled), (1, 0));
        // The callback received the held stream exactly once. A failed
        // compensation cannot be reconciled locally, so it stays held.
        let held = retained.lock().unwrap().clone();
        assert_eq!(held.len(), 1);
        assert_eq!(
            (held[0].method.clone(), held[0].path.as_str()),
            (Method::POST, "/s")
        );
        let assessment = held[0].report.assessment().unwrap().unwrap();
        assert_eq!(
            assessment.cleanup,
            ranvier_runtime::streaming_report_handle::StreamCleanupAssessment::Incomplete
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        assert_eq!(
            held[0].report.release_settled_until(deadline).await,
            Err(ranvier_runtime::streaming_report_handle::StreamLocalRetirementError::RecoveryReviewRequired)
        );
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn retained_sse_stream_is_reconciled_and_released_through_the_callback_handle() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use supervised_sse::*;
        struct ChildResources {
            undos: AtomicUsize,
        }
        #[derive(Clone)]
        struct ChildEffect;
        #[async_trait::async_trait]
        impl Transition<(), ()> for ChildEffect {
            type Error = String;
            type Resources = ChildResources;
            async fn run(&self, _: (), _: &ChildResources, _: &mut Bus) -> Outcome<(), String> {
                Outcome::Next(())
            }
        }
        #[derive(Clone)]
        struct ChildUndo;
        #[async_trait::async_trait]
        impl Transition<(), ()> for ChildUndo {
            type Error = String;
            type Resources = ChildResources;
            async fn run(
                &self,
                _: (),
                resources: &ChildResources,
                _: &mut Bus,
            ) -> Outcome<(), String> {
                resources.undos.fetch_add(1, Ordering::SeqCst);
                Outcome::Next(())
            }
        }
        /// Prefix step that runs a nested Axon with its own resources and
        /// leaves the child's compensation unfinished.
        #[derive(Clone)]
        struct OwnedChildStep(Arc<std::sync::Mutex<Option<Arc<ChildResources>>>>);
        #[async_trait::async_trait]
        impl Transition<(), ()> for OwnedChildStep {
            type Error = String;
            type Resources = ();
            async fn run(&self, _: (), _: &(), bus: &mut Bus) -> Outcome<(), String> {
                let resources = Arc::new(ChildResources {
                    undos: AtomicUsize::new(0),
                });
                *self.0.lock().unwrap() = Some(resources.clone());
                let child = Axon::<(), (), String, ChildResources>::start("http-owned-child")
                    .with_saga_policy(ranvier_core::saga::SagaPolicy::Enabled)
                    .then_compensated(ChildEffect, ChildUndo);
                match child.execute_owned_child((), resources, bus).await {
                    ranvier_runtime::ExecutionReport::Unpersisted {
                        result: Outcome::Next(()),
                        ..
                    } => Outcome::Next(()),
                    _ => Outcome::Fault("owned child failed".into()),
                }
            }
        }
        let effects = Arc::new(AtomicUsize::new(0));
        let undos = Arc::new(AtomicUsize::new(0));
        let child = Arc::new(std::sync::Mutex::new(None));
        let app = Ranvier::http::<()>().post_sse(
            "/s",
            prefix(
                &effects,
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_compensated(
                OwnedChildStep(child.clone()),
                Undo {
                    calls: undos.clone(),
                    fail: false,
                },
            )
            .then_stream(Source::Finite),
        );
        let retained = Arc::new(std::sync::Mutex::new(Vec::<RetainedStream>::new()));
        let sink = retained.clone();
        // One custody slot for the stream root, one for the nested child.
        let registry = ManagedTaskRegistry::with_limit(2).with_stream_retained(Some(Arc::new(
            move |stream: RetainedStream| sink.lock().unwrap().push(stream),
        )));
        // Unfinished child compensation leaves prefix cleanup incomplete: the
        // stream is refused before any item and held for recovery review.
        let response = call(&app, &registry).await;
        assert_ne!(response.status(), StatusCode::OK);
        let held = retained.lock().unwrap().clone();
        assert_eq!(held.len(), 1);
        let handle = held[0].report.clone();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        // Operator recovery: undo the child with its own resources, then the
        // two prefix rows, in LIFO order.
        let mut outcomes = Vec::new();
        loop {
            match handle.reconcile_next_local_compensation_until(deadline).await {
                Ok(outcome) => outcomes.push(outcome),
                Err(ranvier_runtime::streaming_report_handle::StreamLocalRecoveryError::RecoveryBlocked) => break,
                Err(other) => panic!("unexpected recovery error {other:?}"),
            }
        }
        assert_eq!(
            outcomes,
            vec![ranvier_runtime::SagaRollbackOutcome::Completed; 3]
        );
        assert_eq!(
            child
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .undos
                .load(Ordering::SeqCst),
            1
        );
        assert_eq!(undos.load(Ordering::SeqCst), 2);
        assert_eq!(handle.release_settled_until(deadline).await, Ok(()));
        drop(held);
        drop(handle);
        retained.lock().unwrap().clear();
        // Both custody slots are free again.
        let first = registry.streams.reserve().expect("root slot");
        let second = registry.streams.reserve().expect("second slot");
        drop((first, second));
    }
    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_capacity_sse_route_rejects_before_user_callbacks() {
        #[derive(Clone)]
        struct Init;
        #[async_trait::async_trait]
        impl ranvier_core::streaming::StreamingTransition<()> for Init {
            type Item = String;
            type Error = String;
            type Resources = ();
            async fn run_stream(
                &self,
                _: (),
                _: &(),
                _: &mut Bus,
            ) -> Result<Pin<Box<dyn futures_util::Stream<Item = String> + Send>>, String>
            {
                panic!("closed route must not initialize")
            }
        }
        let callbacks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = callbacks.clone();
        let app = Ranvier::http::<()>()
            .bus_injector(move |_, _| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
            .post_sse(
                "/closed",
                Axon::<(), (), String>::start("closed-route").then_stream(Init),
            );
        let registry = ManagedTaskRegistry::with_limit(0);
        let (mut parts, _) = Request::builder()
            .method("POST")
            .uri("/closed")
            .body(())
            .unwrap()
            .into_parts();
        parts.extensions.insert(RequestTaskOwner(registry.clone()));
        let response = call_first_route(&app, parts).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["code"], "managed_task_capacity_exhausted");
        assert_eq!(body["reconciliation_required"], false);
        assert_eq!(
            callbacks.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "closed task admission must precede user injectors"
        );
        assert!(registry.tasks.lock().await.is_empty());
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_reservation_is_counted_before_start_and_retains_rejected_work() {
        let registry = ManagedTaskRegistry::default();
        let reservation = registry.reserve().await.unwrap();
        assert_eq!(registry.tasks.lock().await.len(), 1);
        let report = registry.drain_until(tokio::time::Instant::now()).await;
        assert_eq!(report.forced_aborts, 1);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let executed = calls.clone();
        let Err(retained) = reservation.start(async move {
            executed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }) else {
            panic!("aborted reservation accepted work")
        };
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        retained.await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(matches!(
            registry.reserve().await,
            Err(TaskReservationError::Closed)
        ));
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_reservation_drop_and_start_both_complete_drain() {
        for start in [false, true] {
            let registry = ManagedTaskRegistry::default();
            let reservation = registry.reserve().await.unwrap();
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            if start {
                let executed = calls.clone();
                assert!(
                    reservation
                        .start(async move {
                            executed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        })
                        .is_ok()
                );
            } else {
                drop(reservation);
            }
            let report = registry
                .drain_until(tokio::time::Instant::now() + Duration::from_secs(1))
                .await;
            assert_eq!(report.forced_aborts, 0);
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                usize::from(start)
            );
            assert!(registry.tasks.lock().await.is_empty());
        }
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_reservation_capacity_recovers_after_slot_release() {
        let registry = ManagedTaskRegistry::with_limit(1);
        let slot = registry.reserve().await.unwrap();
        assert!(matches!(
            registry.reserve().await,
            Err(TaskReservationError::Capacity)
        ));
        drop(slot);
        // Observe completion of the actual oneshot receiver before reserving again.
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                match registry.reserve().await {
                    Ok(slot) => {
                        drop(slot);
                        break;
                    }
                    Err(TaskReservationError::Capacity) => tokio::task::yield_now().await,
                    Err(_) => panic!("capacity recovery closed registry"),
                }
            }
        })
        .await
        .unwrap();
        let report = registry
            .drain_until(tokio::time::Instant::now() + Duration::from_secs(1))
            .await;
        assert_eq!(report.forced_aborts, 0);
    }

    #[cfg(feature = "streaming")]
    #[tokio::test]
    async fn managed_task_capacity_configuration_is_shared_by_raw_service_clones() {
        let service = Ranvier::http::<()>()
            .managed_task_capacity(1)
            .into_raw_service(());
        let cloned = service.clone();
        let reservation = service.task_registry.reserve().await.unwrap();
        assert!(matches!(
            cloned.task_registry.reserve().await,
            Err(TaskReservationError::Capacity)
        ));
        drop(reservation);
        assert_eq!(
            service
                .drain_tasks(Duration::from_secs(1))
                .await
                .forced_aborts,
            0
        );
        assert!(matches!(
            cloned.task_registry.reserve().await,
            Err(TaskReservationError::Closed)
        ));
        let disabled = Ranvier::http::<()>()
            .managed_task_capacity(0)
            .into_raw_service(());
        assert!(matches!(
            disabled.task_registry.reserve().await,
            Err(TaskReservationError::Capacity)
        ));
    }

    #[tokio::test]
    async fn managed_task_zero_capacity_keeps_ordinary_http_available() {
        #[derive(Clone)]
        struct Ping;
        #[async_trait::async_trait]
        impl Transition<(), String> for Ping {
            type Error = String;
            type Resources = ();
            async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
                Outcome::Next("pong".to_string())
            }
        }
        let app = crate::test_harness::TestApp::new(
            Ranvier::http::<()>().managed_task_capacity(0).get(
                "/ping",
                Axon::<(), (), String>::start("zero-capacity-ping").then(Ping),
            ),
            (),
        );
        let response = app
            .send(crate::test_harness::TestRequest::get("/ping"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.text().unwrap(), "pong");
    }

    #[test]
    fn cancellation_http_status_is_shared_by_ordinary_and_streaming_routes() {
        let deadline = cancellation_http_response(&CancellationContext::new(
            CancellationReason::DeadlineExceeded,
        ));
        let shutdown = cancellation_http_response(&CancellationContext::new(
            CancellationReason::OperatorShutdown,
        ));
        let explicit =
            cancellation_http_response(&CancellationContext::new(CancellationReason::Explicit));

        assert_eq!(deadline.status(), StatusCode::REQUEST_TIMEOUT);
        assert_eq!(shutdown.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(explicit.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn timeout_layer_returns_408_for_slow_route() {
        #[derive(Clone)]
        struct SlowRoute;

        #[async_trait]
        impl Transition<(), String> for SlowRoute {
            type Error = String;
            type Resources = ();

            async fn run(
                &self,
                _state: (),
                _resources: &Self::Resources,
                _bus: &mut Bus,
            ) -> Outcome<String, Self::Error> {
                tokio::time::sleep(Duration::from_millis(80)).await;
                Outcome::next("slow-ok".to_string())
            }
        }

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe");
        let addr = probe.local_addr().expect("local addr");
        drop(probe);

        let ingress = HttpIngress::<()>::new()
            .bind(addr.to_string())
            .timeout_layer(Duration::from_millis(10))
            .get(
                "/slow",
                Axon::<(), (), String, ()>::new("Slow").then(SlowRoute),
            );

        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            ingress
                .run_with_shutdown_signal((), async move {
                    let _ = shutdown_rx.await;
                })
                .await
        });

        let mut stream = connect_with_retry(addr).await;
        stream
            .write_all(b"GET /slow HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("write request");

        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read response");
        let response = String::from_utf8_lossy(&buf);
        assert!(response.starts_with("HTTP/1.1 408"), "{response}");

        let _ = shutdown_tx.send(());
        server
            .await
            .expect("server join")
            .expect("server shutdown should succeed");
    }

    #[derive(Clone)]
    struct RecordingCancellationCompensation {
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl ranvier_runtime::persistence::CompensationHook for RecordingCancellationCompensation {
        async fn compensate(
            &self,
            _context: ranvier_runtime::persistence::CompensationContext,
        ) -> anyhow::Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn timeout_layer_surfaces_pending_intent_for_reconciliation_without_compensation() {
        #[derive(Clone)]
        struct NeverCompletes {
            started: Arc<std::sync::atomic::AtomicBool>,
        }

        #[async_trait]
        impl Transition<(), String> for NeverCompletes {
            type Error = String;
            type Resources = ();

            async fn run(
                &self,
                _state: (),
                _resources: &(),
                _bus: &mut Bus,
            ) -> Outcome<String, String> {
                self.started.store(true, Ordering::SeqCst);
                std::future::pending::<()>().await;
                Outcome::Next("unreachable".to_string())
            }
        }

        // The deadline must expire after the transition has started (its Intent
        // is recorded first); a deadline that fires before the step starts is a
        // plain 408. 10ms was too tight when the whole workspace test suite ran,
        // so give the step ample time to start; it never completes anyway.
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let store = Arc::new(ranvier_runtime::persistence::InMemoryPersistenceStore::new());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let store_for_bus = store.clone();
        let calls_for_bus = calls.clone();
        let ingress = HttpIngress::<()>::new()
            .timeout_layer(Duration::from_millis(250))
            .bus_injector(move |_parts, bus| {
                let store_dyn: Arc<dyn ranvier_runtime::persistence::PersistenceStore> =
                    store_for_bus.clone();
                bus.insert(ranvier_runtime::persistence::PersistenceHandle::from_arc(
                    store_dyn,
                ));
                bus.insert(ranvier_runtime::persistence::PersistenceTraceId::new(
                    "http-timeout-cancelled",
                ));
                bus.insert(ranvier_runtime::persistence::CompensationHandle::from_hook(
                    RecordingCancellationCompensation {
                        calls: calls_for_bus.clone(),
                    },
                ));
            })
            .get(
                "/slow",
                Axon::<(), (), String, ()>::new("HttpTimeoutCancellation").then(NeverCompletes {
                    started: started.clone(),
                }),
            );
        let app = crate::test_harness::TestApp::new(ingress, ());

        let response = app
            .send(crate::test_harness::TestRequest::get("/slow"))
            .await
            .expect("timeout response");
        assert!(
            started.load(Ordering::SeqCst),
            "the deadline expired before the transition started; the test did not reach the in-flight Intent path"
        );
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let report: serde_json::Value = response.json().expect("durability report");
        assert_eq!(report["durability"], "unconfirmed");
        assert_eq!(report["effect"], "may_have_run");
        assert_eq!(report["operation"], "pending_intent");
        assert_eq!(report["reconciliation_required"], true);
        assert_eq!(report["result"]["terminal"], "cancelled");

        use ranvier_runtime::persistence::PersistenceStore as _;
        let trace = store
            .load("http-timeout-cancelled")
            .await
            .expect("load trace")
            .expect("timeout trace");
        // The transition Intent is unresolved; do not run automatic compensation or append a terminal row.
        assert_eq!(trace.completion, None);
        assert_eq!(trace.events.len(), 2);
        assert_eq!(
            trace.events[0].event_type,
            ranvier_runtime::persistence::PersistenceEventType::Enter
        );
        assert_eq!(
            trace.events[1].event_type,
            ranvier_runtime::persistence::PersistenceEventType::Intent
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn managed_shutdown_reaches_in_flight_axon_before_drain() {
        #[derive(Clone)]
        struct WaitForShutdown {
            entered: Arc<tokio::sync::Notify>,
            saw_token: Arc<AtomicBool>,
        }

        #[async_trait]
        impl Transition<(), String> for WaitForShutdown {
            type Error = String;
            type Resources = ();

            async fn run(
                &self,
                _state: (),
                _resources: &(),
                bus: &mut Bus,
            ) -> Outcome<String, String> {
                self.saw_token
                    .store(bus.cancellation_token().is_some(), Ordering::SeqCst);
                self.entered.notify_one();
                std::future::pending::<()>().await;
                Outcome::Next("unreachable".to_string())
            }
        }

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe");
        let addr = probe.local_addr().expect("local addr");
        drop(probe);
        let entered = Arc::new(tokio::sync::Notify::new());
        let saw_token = Arc::new(AtomicBool::new(false));
        let token = CancellationToken::new();
        let ingress = HttpIngress::<()>::new()
            .bind(addr.to_string())
            .graceful_shutdown(Duration::from_millis(500))
            .get(
                "/wait",
                Axon::<(), (), String, ()>::new("ShutdownCancellation").then(WaitForShutdown {
                    entered: entered.clone(),
                    saw_token: saw_token.clone(),
                }),
            );
        let server_token = token.clone();
        let server =
            tokio::spawn(async move { ingress.run_with_cancellation((), server_token).await });

        let mut stream = connect_with_retry(addr).await;
        stream
            .write_all(b"GET /wait HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("write request");
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("Axon should start");
        assert!(token.cancel(CancellationReason::OperatorShutdown));

        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .expect("read shutdown response");
        assert!(
            String::from_utf8_lossy(&response).starts_with("HTTP/1.1 503"),
            "{}",
            String::from_utf8_lossy(&response)
        );
        assert!(saw_token.load(Ordering::SeqCst));
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("managed server should stop")
            .expect("server join")
            .expect("server shutdown");
    }

    // P2-5 X13: a shutdown that cancels an in-flight execution runs its
    // cleanup inside the configured `CleanupBudget`, well before the drain
    // deadline, even when the compensation hook never returns.
    #[tokio::test]
    async fn managed_shutdown_cleanup_is_bounded_by_cleanup_budget() {
        #[derive(Clone)]
        struct WaitForShutdown(Arc<tokio::sync::Notify>);

        #[async_trait]
        impl Transition<(), String> for WaitForShutdown {
            type Error = String;
            type Resources = ();

            async fn run(&self, _: (), _: &(), _: &mut Bus) -> Outcome<String, String> {
                self.0.notify_one();
                std::future::pending::<()>().await;
                Outcome::Next("unreachable".to_string())
            }
        }

        #[derive(Clone)]
        struct HangCompensation(Arc<std::sync::atomic::AtomicUsize>);

        #[async_trait]
        impl ranvier_runtime::CompensationHook for HangCompensation {
            async fn compensate(
                &self,
                _: ranvier_runtime::CompensationContext,
            ) -> anyhow::Result<()> {
                self.0.fetch_add(1, Ordering::SeqCst);
                std::future::pending().await
            }
        }

        let probe = std::net::TcpListener::bind("127.0.0.1:0").expect("bind probe");
        let addr = probe.local_addr().expect("local addr");
        drop(probe);
        let entered = Arc::new(tokio::sync::Notify::new());
        let hooks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hook = HangCompensation(hooks.clone());
        let token = CancellationToken::new();
        let ingress = HttpIngress::<()>::new()
            .bind(addr.to_string())
            .graceful_shutdown(Duration::from_secs(5))
            .bus_injector(move |_, bus| {
                bus.insert(ranvier_runtime::CompensationHandle::from_hook(hook.clone()));
                bus.insert(ranvier_runtime::CleanupBudget(Duration::from_millis(200)));
            })
            .get(
                "/wait",
                Axon::<(), (), String, ()>::new("ShutdownCleanupBudget")
                    .then(WaitForShutdown(entered.clone())),
            );
        let server_token = token.clone();
        let server =
            tokio::spawn(async move { ingress.run_with_cancellation((), server_token).await });

        let mut stream = connect_with_retry(addr).await;
        stream
            .write_all(
                b"GET /wait HTTP/1.1
Host: localhost
Connection: close

",
            )
            .await
            .expect("write request");
        tokio::time::timeout(Duration::from_secs(2), entered.notified())
            .await
            .expect("Axon should start");
        let started = std::time::Instant::now();
        assert!(token.cancel(CancellationReason::OperatorShutdown));

        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response).await;
        tokio::time::timeout(Duration::from_secs(2), server)
            .await
            .expect("cleanup budget, not the 5 s drain deadline, ends the shutdown")
            .expect("server join")
            .expect("server shutdown");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(hooks.load(Ordering::SeqCst), 1);
    }
}
