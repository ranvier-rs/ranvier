//! Inspector: read a workflow's state and history, and act on a stopped one.
//!
//! **Removed in 0.56 (announced in 0.55):** the development-time routes (live
//! events, debug control, breakpoints, relay, route samples) and the `axum`
//! types in this crate's public API. The changelog lists the routes that go
//! and the routes that stay.

pub mod alert;
pub mod approval;
pub mod auth;
pub use auth::CredentialRole;
pub mod breakpoint;
pub mod lineage;
pub mod metrics;
pub mod payload;
pub mod prometheus;
pub mod relay;
pub mod routes;
pub mod schema;
pub mod stall;
mod trace_registry;
pub mod trace_store;

use trace_registry::TraceRegistryStorage;

use async_trait::async_trait;
use axum::{
    Json, Router,
    extract::{
        DefaultBodyLimit, FromRequestParts, Path as AxPath, Query, Request, State,
        rejection::JsonRejection,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use futures::{SinkExt, StreamExt};
use ranvier_core::cancellation::{CancellationReason, CancellationToken};
use ranvier_core::config::ResolvedRuntimeConfig;
use ranvier_core::event::DlqReader;
use ranvier_core::prelude::DebugControl;
use ranvier_core::runtime_policy::{
    PolicyComponent, PolicyField, PolicyObservation, PolicyValue, RuntimeProfile,
    StartupPolicyCode, StartupPolicyContribution, StartupPolicyError, StartupPolicyProvider,
};
use ranvier_core::schematic::{NodeKind, Schematic};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Read and recovery access to persisted traces, served by
/// `GET /api/v1/state/:trace_id` (wire `inspector.state.v1`) and
/// `POST /api/v1/state/:trace_id/resume`.
#[async_trait]
pub trait StateInspector: Send + Sync {
    /// The stored state of one trace. The errors are distinct so that a
    /// consumer reconciling a lost reply never mistakes an unavailable store
    /// for a missing trace (M428 `STATE-QUERY-RESULT-CONTRACT-01`).
    async fn get_state(&self, trace_id: &str) -> Result<StateSnapshot, StateQueryError>;
    /// Records a manual intervention (a jump to `target_node`) bound to a
    /// revision. With `expected_revision`, the intervention is bound to the
    /// revision the caller observed and refused if the trace has moved on;
    /// without it, to the current revision. Returns the bound revision.
    /// Recording does not resume execution (M428 D-M428-1).
    async fn force_resume(
        &self,
        trace_id: &str,
        target_node: &str,
        payload_override: Option<Value>,
        expected_revision: Option<u64>,
    ) -> Result<u64, InterventionError>;
    /// Open (not completed) traces of this circuit, one page, as JSON with
    /// `traces` and `next_cursor` (`ranvier-runtime`'s `OpenTracePage`).
    /// The default reports [`StateQueryError::NotConfigured`].
    async fn list_open(&self, request: &OpenTraceRequest) -> Result<Value, StateQueryError> {
        let _ = request;
        Err(StateQueryError::NotConfigured)
    }
    /// Read-only diagnosis of one trace (`ranvier.diagnosis.v1` JSON).
    /// The default reports [`StateQueryError::NotConfigured`].
    async fn diagnose(
        &self,
        trace_id: &str,
        request: &DiagnoseRequest,
    ) -> Result<Value, StateQueryError> {
        let _ = (trace_id, request);
        Err(StateQueryError::NotConfigured)
    }
    /// [`StateInspector::force_resume`] recorded on behalf of `operator`
    /// (the authenticated principal). The default ignores the principal.
    async fn force_resume_as(
        &self,
        trace_id: &str,
        target_node: &str,
        payload_override: Option<Value>,
        expected_revision: Option<u64>,
        operator: Option<&str>,
    ) -> Result<u64, InterventionError> {
        let _ = operator;
        self.force_resume(trace_id, target_node, payload_override, expected_revision)
            .await
    }
    /// Plan, and unless `request.dry_run` write, an operator action (O3) as
    /// one atomic store call. Returns the plan as JSON with `applied`. The
    /// Inspector decides approval before calling this with `dry_run: false`.
    /// The default reports [`ActionError::NotConfigured`].
    async fn act(&self, trace_id: &str, request: &ActionRequest) -> Result<Value, ActionError> {
        let _ = (trace_id, request);
        Err(ActionError::NotConfigured)
    }
}

/// Why [`StateInspector::force_resume`] recorded nothing. Each variant has a
/// stable wire code ([`InterventionError::code`]); `reason` texts are not
/// sent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InterventionError {
    /// The store has no trace with this id.
    NotFound,
    /// No state source is configured.
    NotConfigured,
    /// Reading or writing the store failed.
    StoreUnavailable { reason: String },
    /// The trace is at another revision than the caller expected.
    StaleRevision { expected: u64, actual: u64 },
    /// The trace already ended (terminal event or completion recorded).
    TraceFinished,
    /// Another intervention is already bound to this revision.
    AlreadyBound { revision: u64 },
    /// Another writer changed the trace during the write.
    ConcurrentUpdate,
}

impl InterventionError {
    /// Stable wire code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "trace_not_found",
            Self::NotConfigured => "state_query_not_configured",
            Self::StoreUnavailable { .. } => "state_store_unavailable",
            Self::StaleRevision { .. } => "stale_revision",
            Self::TraceFinished => "trace_finished",
            Self::AlreadyBound { .. } => "intervention_exists",
            Self::ConcurrentUpdate => "concurrent_update",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::NotConfigured | Self::StoreUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            Self::StaleRevision { .. }
            | Self::TraceFinished
            | Self::AlreadyBound { .. }
            | Self::ConcurrentUpdate => StatusCode::CONFLICT,
        }
    }
}

/// A persisted trace as returned by [`StateInspector::get_state`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct StateSnapshot {
    /// Number of stored events. This is the revision an intervention binds
    /// to (`Intervention::expected_event_sequence` in ranvier-runtime), and it
    /// never decreases for a trace.
    pub revision: u64,
    /// Read-only classification of the stored history.
    pub reconciliation: StateReconciliation,
    /// The stored trace as JSON.
    pub trace: Value,
}

impl StateSnapshot {
    pub fn new(revision: u64, reconciliation: StateReconciliation, trace: Value) -> Self {
        Self {
            revision,
            reconciliation,
            trace,
        }
    }
}

/// Wire form of ranvier-runtime's `TraceReconciliation`. An `invalid`
/// history carries no reason on the wire; the reason is logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[non_exhaustive]
pub enum StateReconciliation {
    /// No open intent and no terminal event.
    Open,
    /// An effect intent has no result; the effect may have run.
    PendingIntent {
        event_sequence: u64,
        step: u64,
        node_id: Option<String>,
    },
    /// The terminal event is recorded but completion is not.
    TerminalWithoutCompletion,
    /// The trace is complete.
    Completed { completion: StateCompletion },
    /// Completion is recorded without a terminal event.
    CompletedWithoutTerminal,
    /// The history does not follow the current format.
    Invalid,
}

/// How a completed trace ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StateCompletion {
    Success,
    Fault,
    Cancelled,
    Compensated,
}

/// Why [`StateInspector::get_state`] returned no state. Each variant has a
/// stable wire code ([`StateQueryError::code`]); `reason` texts are logged,
/// never sent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StateQueryError {
    /// The store has no trace with this id.
    NotFound,
    /// No state source is configured (no `StateInspector`, or no store).
    NotConfigured,
    /// Reading the store failed.
    StoreUnavailable { reason: String },
    /// The stored value could not be serialized.
    Invalid { reason: String },
    /// The configured store cannot list open traces.
    ListUnsupported,
}

impl StateQueryError {
    /// Stable wire code: `trace_not_found`, `state_query_not_configured`,
    /// `state_store_unavailable`, `state_invalid` or `open_list_unsupported`.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "trace_not_found",
            Self::NotConfigured => "state_query_not_configured",
            Self::StoreUnavailable { .. } => "state_store_unavailable",
            Self::Invalid { .. } => "state_invalid",
            Self::ListUnsupported => "open_list_unsupported",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::NotConfigured | Self::StoreUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            Self::Invalid { .. } => StatusCode::INTERNAL_SERVER_ERROR,
            Self::ListUnsupported => StatusCode::NOT_IMPLEMENTED,
        }
    }
}

/// Query of `GET /api/v1/open`. The circuit is the one this Inspector serves.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct OpenTraceRequest {
    /// Only traces whose last event is at least this many milliseconds old.
    pub older_than_ms: Option<u64>,
    /// Page size (the store clamps it).
    pub limit: Option<usize>,
    /// `next_cursor` of the previous page.
    pub cursor: Option<String>,
}

/// Inputs of `GET /api/v1/diagnosis/:trace_id`, from the Inspector's
/// configuration ([`Inspector::with_diagnosis_fault_payload`],
/// [`Inspector::with_rerun_safe_steps`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnoseRequest {
    /// Include the recorded fault payload (application data).
    pub include_fault: bool,
    /// Step labels the application declares safe to run again with the same input.
    pub rerun_safe: Vec<String>,
}

/// An operator action (O3) passed to [`StateInspector::act`]: the body of
/// `POST /api/v1/actions/:trace_id`, plus who asked and who approved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ActionRequest {
    /// The action as JSON, for example
    /// `{"action": "record_ran", "result": {"Next": 15}}` (ranvier-runtime's
    /// `OperatorAction`).
    pub action: Value,
    /// Revision (event count) the operator decided on. Nothing is written if
    /// the trace has moved on.
    pub expected_revision: u64,
    /// Return the plan without writing.
    #[serde(default)]
    pub dry_run: bool,
    /// Free-text reason, recorded in the audit event.
    #[serde(default)]
    pub reason: Option<String>,
    /// Authenticated principal that requested the action (set by the
    /// Inspector, never read from the body).
    #[serde(skip_deserializing)]
    pub operator: Option<String>,
    /// Principal that approved the action (set by the Inspector).
    #[serde(skip_deserializing)]
    pub approver: Option<String>,
    /// Step labels declared rerun-safe ([`Inspector::with_rerun_safe_steps`]).
    #[serde(skip)]
    pub rerun_safe: Vec<String>,
}

impl ActionRequest {
    pub fn new(action: Value, expected_revision: u64) -> Self {
        Self {
            action,
            expected_revision,
            dry_run: false,
            reason: None,
            operator: None,
            approver: None,
            rerun_safe: Vec::new(),
        }
    }
}

/// Why [`StateInspector::act`] wrote nothing. Each variant has a stable wire
/// code ([`ActionError::code`]); store `reason` texts are logged, not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActionError {
    /// No state source is configured.
    NotConfigured,
    /// The store has no trace with this id.
    NotFound,
    /// The store does not support atomic operator batches.
    Unsupported,
    /// The action JSON is not a known action or has invalid input.
    InvalidAction { message: String },
    /// The action does not fit the trace's state.
    NotApplicable { message: String },
    /// The trace is at another revision than the caller expected.
    StaleRevision { expected: u64, actual: u64 },
    /// Another writer changed the trace during the write.
    ConcurrentUpdate,
    /// Reading or writing the store failed.
    StoreUnavailable { reason: String },
}

impl ActionError {
    /// Stable wire code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "state_query_not_configured",
            Self::NotFound => "trace_not_found",
            Self::Unsupported => "operator_batch_unsupported",
            Self::InvalidAction { .. } => "invalid_action_input",
            Self::NotApplicable { .. } => "action_not_applicable",
            Self::StaleRevision { .. } => "stale_revision",
            Self::ConcurrentUpdate => "concurrent_update",
            Self::StoreUnavailable { .. } => "state_store_unavailable",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::NotConfigured | Self::StoreUnavailable { .. } => StatusCode::SERVICE_UNAVAILABLE,
            Self::Unsupported => StatusCode::NOT_IMPLEMENTED,
            Self::InvalidAction { .. } => StatusCode::BAD_REQUEST,
            Self::NotApplicable { .. } | Self::StaleRevision { .. } | Self::ConcurrentUpdate => {
                StatusCode::CONFLICT
            }
        }
    }

    fn body(&self, trace_id: &str) -> Value {
        let mut body = serde_json::json!({
            "kind": "inspector.action.error.v1",
            "error": self.code(),
            "trace_id": trace_id,
        });
        match self {
            Self::InvalidAction { message } | Self::NotApplicable { message } => {
                body["message"] = message.clone().into();
            }
            Self::StaleRevision { expected, actual } => {
                body["expected_revision"] = (*expected).into();
                body["revision"] = (*actual).into();
            }
            _ => {}
        }
        body
    }
}

use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tracing::{Event, Id, Subscriber};
use tracing_subscriber::{Layer, layer::Context, registry::LookupSpan};

static EVENT_CHANNEL: OnceLock<broadcast::Sender<String>> = OnceLock::new();
static TRACE_REGISTRY: OnceLock<Arc<Mutex<ActiveTraceRegistry>>> = OnceLock::new();
static PAYLOAD_POLICY: OnceLock<payload::PayloadCapturePolicy> = OnceLock::new();
const QUICK_VIEW_HTML: &str = include_str!("quick_view/index.html");
const QUICK_VIEW_JS: &str = include_str!("quick_view/app.js");
const QUICK_VIEW_CSS: &str = include_str!("quick_view/styles.css");
const INSPECTOR_API_VERSION: &str = "1.0";

#[derive(Clone, Debug, serde::Serialize)]
pub struct TraceRecord {
    pub trace_id: String,
    pub circuit: String,
    pub status: TraceStatus,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub duration_ms: Option<u64>,
    pub outcome_type: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TraceStatus {
    Active,
    Completed,
    Faulted,
}

pub struct ActiveTraceRegistry {
    storage: TraceRegistryStorage,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct TraceRegistryStats {
    pub active_count: usize,
    pub recent_count: usize,
    pub max_recent: usize,
    pub ttl_pruned: u64,
    pub capacity_evicted: u64,
}

impl ActiveTraceRegistry {
    fn new() -> Self {
        Self {
            storage: TraceRegistryStorage::new(10_000, 3_600_000),
        }
    }

    fn with_config(max_recent: usize, trace_ttl_ms: u64) -> Self {
        Self {
            storage: TraceRegistryStorage::new(max_recent, trace_ttl_ms),
        }
    }

    fn register(&mut self, circuit: String, trace_id: Option<String>) -> Option<String> {
        self.storage.register(circuit, trace_id)
    }

    fn complete(&mut self, trace_id: &str, outcome_type: Option<String>, duration_ms: Option<u64>) {
        self.storage.complete(trace_id, outcome_type, duration_ms);
    }

    fn list_all(&self) -> Vec<TraceRecord> {
        self.storage.list_all()
    }

    /// Number of currently active (in-flight) traces.
    pub fn active_count(&self) -> usize {
        self.storage.active_count()
    }

    /// Number of recently completed traces in the ring buffer.
    pub fn recent_count(&self) -> usize {
        self.storage.recent_count()
    }

    pub fn stats(&self) -> TraceRegistryStats {
        self.storage.stats()
    }
}

pub fn get_trace_registry() -> Arc<Mutex<ActiveTraceRegistry>> {
    TRACE_REGISTRY
        .get_or_init(|| Arc::new(Mutex::new(ActiveTraceRegistry::new())))
        .clone()
}

/// Initialize the trace registry with custom configuration.
/// Must be called before `get_trace_registry()` for config to take effect.
fn init_trace_registry(config: &TraceRegistryConfig) -> Result<(), std::io::Error> {
    let max_traces = config.max_traces;
    let trace_ttl_ms = duration_millis_saturating(config.trace_ttl);
    let registry = TRACE_REGISTRY.get_or_init(|| {
        Arc::new(Mutex::new(ActiveTraceRegistry::with_config(
            max_traces,
            trace_ttl_ms,
        )))
    });
    let configured = registry
        .lock()
        .map(|registry| registry.storage.has_config(max_traces, trace_ttl_ms))
        .unwrap_or(false);
    if configured {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Inspector trace registry was initialized with a different retention policy",
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LegacyInspectorMode {
    Valid(RuntimeProfile),
    Invalid,
}

impl LegacyInspectorMode {
    fn parse(mode: &str) -> Self {
        match mode.to_ascii_lowercase().as_str() {
            "dev" | "development" => Self::Valid(RuntimeProfile::Development),
            "prod" | "production" => Self::Valid(RuntimeProfile::Production),
            _ => Self::Invalid,
        }
    }

    fn profile_or_development(self) -> RuntimeProfile {
        match self {
            Self::Valid(profile) => profile,
            Self::Invalid => RuntimeProfile::Development,
        }
    }
}

fn profile_label(profile: RuntimeProfile) -> &'static str {
    match profile {
        RuntimeProfile::Development => "dev",
        RuntimeProfile::Production => "prod",
    }
}

#[derive(Clone, Copy, Debug)]
struct SurfacePolicy {
    expose_internal: bool,
    expose_events: bool,
    expose_quick_view: bool,
    /// The operations routes (open list, diagnosis, actions, approvals).
    /// On in development; in production only with
    /// [`Inspector::with_ops_surface`] and principal credentials.
    expose_ops: bool,
}

impl SurfacePolicy {
    fn for_profile(profile: RuntimeProfile) -> Self {
        match profile {
            RuntimeProfile::Development => Self {
                expose_internal: true,
                expose_events: true,
                expose_quick_view: true,
                expose_ops: true,
            },
            RuntimeProfile::Production => Self {
                expose_internal: false,
                expose_events: false,
                expose_quick_view: false,
                expose_ops: false,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AccessRole {
    Viewer,
    Operator,
    Admin,
}

#[derive(Clone, Copy, Debug)]
struct AuthPolicy {
    enforce_headers: bool,
    require_tenant_for_internal: bool,
    enforce_headers_valid: bool,
    require_tenant_for_internal_valid: bool,
}

impl AuthPolicy {
    fn default() -> Self {
        Self {
            enforce_headers: false,
            require_tenant_for_internal: false,
            enforce_headers_valid: true,
            require_tenant_for_internal_valid: true,
        }
    }

    /// The policy in force for a profile. Production always requires a valid
    /// `X-Ranvier-Role` (owner decision D-M428-2, 2026-12-01): role
    /// enforcement cannot be turned off there, whatever the configuration says.
    fn effective_for(self, profile: RuntimeProfile) -> Self {
        Self {
            enforce_headers: self.enforce_headers || profile == RuntimeProfile::Production,
            ..self
        }
    }

    fn from_env() -> Self {
        let (enforce_headers, enforce_headers_valid) =
            env_flag_with_validity("RANVIER_AUTH_ENFORCE", false);
        let (require_tenant_for_internal, require_tenant_for_internal_valid) =
            env_flag_with_validity("RANVIER_AUTH_REQUIRE_TENANT_INTERNAL", false);
        Self {
            enforce_headers,
            require_tenant_for_internal,
            enforce_headers_valid,
            require_tenant_for_internal_valid,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectionSurface {
    Public,
    Internal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RedactionMode {
    Off,
    Public,
    Strict,
}

impl RedactionMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "public" => Some(Self::Public),
            "strict" => Some(Self::Strict),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct TelemetryRedactionPolicy {
    mode_override: Option<RedactionMode>,
    sensitive_patterns: Vec<String>,
    allow_keys: HashSet<String>,
    valid: bool,
}

impl Default for TelemetryRedactionPolicy {
    fn default() -> Self {
        Self {
            mode_override: None,
            sensitive_patterns: default_sensitive_patterns(),
            allow_keys: HashSet::new(),
            valid: true,
        }
    }
}

impl TelemetryRedactionPolicy {
    fn from_env() -> Self {
        let mut policy = Self::default();

        match std::env::var("RANVIER_TELEMETRY_REDACT_MODE") {
            Ok(raw_mode) => match RedactionMode::parse(&raw_mode) {
                Some(mode) => policy.mode_override = Some(mode),
                None => policy.mark_invalid_mode(),
            },
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => policy.mark_invalid_mode(),
        }

        match std::env::var("RANVIER_TELEMETRY_REDACT_KEYS") {
            Ok(extra) => {
                for key in parse_csv_lower(&extra) {
                    if !policy.sensitive_patterns.contains(&key) {
                        policy.sensitive_patterns.push(key);
                    }
                }
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => policy.mark_invalid_csv(),
        }

        match std::env::var("RANVIER_TELEMETRY_ALLOW_KEYS") {
            Ok(allow) => policy.allow_keys.extend(parse_csv_lower(&allow)),
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => policy.mark_invalid_csv(),
        }

        policy
    }

    fn mark_invalid_mode(&mut self) {
        self.valid = false;
        tracing::warn!("Invalid RANVIER_TELEMETRY_REDACT_MODE (expected: off|public|strict)");
    }

    fn mark_invalid_csv(&mut self) {
        if self.valid {
            tracing::warn!("Invalid non-Unicode Inspector telemetry redaction configuration");
        }
        self.valid = false;
    }

    fn mode_for_surface(&self, surface: ProjectionSurface) -> RedactionMode {
        if let Some(mode) = self.mode_override {
            return mode;
        }

        match surface {
            ProjectionSurface::Public => RedactionMode::Public,
            ProjectionSurface::Internal => RedactionMode::Off,
        }
    }

    fn is_sensitive_key(&self, key: &str) -> bool {
        let lowered = key.to_ascii_lowercase();
        self.sensitive_patterns
            .iter()
            .any(|pattern| lowered.contains(pattern))
    }
}

fn get_sender() -> &'static broadcast::Sender<String> {
    EVENT_CHANNEL.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(100);
        tx
    })
}

/// Configuration for the in-memory trace registry ring buffer.
#[derive(Clone, Debug)]
pub struct TraceRegistryConfig {
    /// Maximum number of traces retained in each active/recent collection.
    /// Default: 10,000.
    pub max_traces: usize,
    /// Time-to-live for traces in the ring buffer.
    /// Traces older than this are pruned on insertion.
    /// Default: 1 hour.
    pub trace_ttl: std::time::Duration,
}

impl Default for TraceRegistryConfig {
    fn default() -> Self {
        Self {
            max_traces: 10_000,
            trace_ttl: std::time::Duration::from_secs(3600),
        }
    }
}

/// Start the Inspector Server.
pub struct Inspector {
    port: u16,
    bind_address: Option<IpAddr>,
    schematic: Arc<Mutex<Schematic>>,
    public_projection: Arc<Mutex<Option<Value>>>,
    internal_projection: Arc<Mutex<Option<Value>>>,
    public_projection_path: Option<String>,
    internal_projection_path: Option<String>,
    profile: RuntimeProfile,
    legacy_mode: Option<LegacyInspectorMode>,
    surface_policy: SurfacePolicy,
    auth_policy: AuthPolicy,
    redaction_policy: TelemetryRedactionPolicy,
    state_inspector: Option<Arc<dyn StateInspector>>,
    diagnosis_request: DiagnoseRequest,
    dlq_reader: Option<Arc<dyn DlqReader>>,
    payload_policy: payload::PayloadCapturePolicy,
    payload_policy_valid: bool,
    relay_state: Option<relay::RelayState>,
    bearer_auth: auth::BearerAuth,
    approval_ttl: std::time::Duration,
    approval_store: Option<Arc<dyn approval::ApprovalStore>>,
    ops_surface: bool,
    allow_unauthenticated: bool,
    trace_registry_config: TraceRegistryConfig,
    trace_store: Option<Arc<dyn trace_store::TraceStore>>,
    alert_dispatcher: Option<Arc<alert::AlertDispatcher>>,
}

impl Inspector {
    pub fn new(schematic: Schematic, port: u16) -> Self {
        // Ensure channel exists
        get_sender();
        let public_projection = default_public_projection(&schematic);
        let internal_projection = default_internal_projection(&schematic);

        let (payload_policy, payload_policy_valid) =
            payload::PayloadCapturePolicy::from_env_with_validity();
        Self {
            port,
            bind_address: None,
            schematic: Arc::new(Mutex::new(schematic)),
            public_projection: Arc::new(Mutex::new(Some(public_projection))),
            internal_projection: Arc::new(Mutex::new(Some(internal_projection))),
            public_projection_path: None,
            internal_projection_path: None,
            profile: RuntimeProfile::Development,
            legacy_mode: None,
            surface_policy: SurfacePolicy::for_profile(RuntimeProfile::Development),
            auth_policy: AuthPolicy::default(),
            redaction_policy: TelemetryRedactionPolicy::from_env(),
            state_inspector: None,
            diagnosis_request: DiagnoseRequest::default(),
            dlq_reader: None,
            payload_policy,
            payload_policy_valid,
            relay_state: None,
            bearer_auth: auth::BearerAuth::default(),
            approval_ttl: approval::DEFAULT_APPROVAL_TTL,
            approval_store: None,
            ops_surface: false,
            allow_unauthenticated: false,
            trace_registry_config: TraceRegistryConfig::default(),
            trace_store: None,
            alert_dispatcher: None,
        }
    }

    /// Configure the relay target for proxying API requests into the running application.
    ///
    /// When set, `/api/v1/relay` will forward requests to the specified URL via `reqwest`.
    ///
    /// ```rust,ignore
    /// let inspector = Inspector::new(schematic, 9090)
    ///     .with_relay_target("http://127.0.0.1:3111")?;
    /// ```
    pub fn with_relay_target(
        mut self,
        target_url: impl Into<String>,
    ) -> Result<Self, relay::RelayConfigError> {
        let config = relay::RelayConfig::new(target_url)?;
        self.relay_state = Some(relay::RelayState::new(config)?);
        Ok(self)
    }

    /// Register HTTP route descriptors for the `/api/v1/routes` endpoint.
    ///
    /// Call this with the route descriptors from your `HttpIngress`.
    pub fn with_routes(self, route_infos: Vec<routes::RouteInfo>) -> Self {
        routes::register_routes(route_infos);
        self
    }

    pub fn with_dlq_reader(mut self, reader: Arc<dyn DlqReader>) -> Self {
        self.dlq_reader = Some(reader);
        self
    }

    pub fn with_payload_capture(mut self, policy: payload::PayloadCapturePolicy) -> Self {
        self.payload_policy = policy;
        self.payload_policy_valid = true;
        self
    }

    pub fn with_state_inspector(mut self, inspector: Arc<dyn StateInspector>) -> Self {
        self.state_inspector = Some(inspector);
        self
    }

    /// Include the recorded fault payload in `GET /api/v1/diagnosis/:trace_id`.
    /// Off by default: the payload is application data. When on, sensitive
    /// keys are masked (public-surface rules, `RANVIER_TELEMETRY_REDACT_KEYS`)
    /// unless `RANVIER_TELEMETRY_REDACT_MODE` explicitly selects another mode.
    pub fn with_diagnosis_fault_payload(mut self, include: bool) -> Self {
        self.diagnosis_request.include_fault = include;
        self
    }

    /// Step labels the application declares safe to run again with the same
    /// input (for example because the provider call carries an idempotency
    /// key). Changes only the diagnosis recommendation.
    pub fn with_rerun_safe_steps<I, S>(mut self, labels: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.diagnosis_request
            .rerun_safe
            .extend(labels.into_iter().map(Into::into));
        self
    }

    /// Attach a read-only public projection artifact.
    pub fn with_public_projection(self, projection: Value) -> Self {
        if let Ok(mut slot) = self.public_projection.lock() {
            *slot = Some(projection);
        }
        self
    }

    /// Attach a read-only internal projection artifact.
    pub fn with_internal_projection(self, projection: Value) -> Self {
        if let Ok(mut slot) = self.internal_projection.lock() {
            *slot = Some(projection);
        }
        self
    }

    /// Load optional projection artifacts from environment variables:
    /// - `RANVIER_TRACE_PUBLIC_PATH`
    /// - `RANVIER_TRACE_INTERNAL_PATH`
    ///
    /// Invalid files are ignored with warning logs; bootstrap projections remain active.
    pub fn with_projection_files_from_env(self) -> Self {
        let mut inspector = self;

        if let Ok(path) = std::env::var("RANVIER_TRACE_PUBLIC_PATH") {
            inspector.public_projection_path = Some(path.clone());
            match read_projection_file(&path) {
                Ok(v) => inspector = inspector.with_public_projection(v),
                Err(e) => tracing::warn!("Failed to load public projection from {}: {}", path, e),
            }
        }

        if let Ok(path) = std::env::var("RANVIER_TRACE_INTERNAL_PATH") {
            inspector.internal_projection_path = Some(path.clone());
            match read_projection_file(&path) {
                Ok(v) => inspector = inspector.with_internal_projection(v),
                Err(e) => tracing::warn!("Failed to load internal projection from {}: {}", path, e),
            }
        }

        inspector
    }

    /// Configure inspector route surface using `RANVIER_MODE=dev|prod`.
    ///
    /// - `dev` (default): expose `/trace/internal`, `/events`, `/quick-view`
    /// - `prod`: hide internal/event/quick-view routes and keep public read-only endpoints
    pub fn with_mode_from_env(mut self) -> Self {
        let mode = match std::env::var("RANVIER_MODE") {
            Ok(value) => LegacyInspectorMode::parse(&value),
            Err(std::env::VarError::NotPresent) => {
                LegacyInspectorMode::Valid(RuntimeProfile::Development)
            }
            Err(std::env::VarError::NotUnicode(_)) => LegacyInspectorMode::Invalid,
        };
        self.legacy_mode = Some(mode);
        self.profile = mode.profile_or_development();
        self.surface_policy = SurfacePolicy::for_profile(self.profile);
        self
    }

    /// Configure inspector route surface explicitly.
    ///
    /// Accepted values:
    /// - `dev` (default)
    /// - `prod` / `production`
    pub fn with_mode(mut self, mode: &str) -> Self {
        let parsed = LegacyInspectorMode::parse(mode);
        self.legacy_mode = Some(parsed);
        self.profile = parsed.profile_or_development();
        self.surface_policy = SurfacePolicy::for_profile(self.profile);
        self
    }

    /// Bind Inspector behavior to the runtime profile resolved by core.
    ///
    /// Use this with [`Self::validate`] for the production-aware path. Legacy
    /// `with_mode` helpers remain available during the compatibility window.
    pub fn with_runtime_profile(mut self, profile: RuntimeProfile) -> Self {
        self.profile = profile;
        self.surface_policy = SurfacePolicy::for_profile(profile);
        self
    }

    /// Select the Inspector listener address explicitly.
    ///
    /// The validated Development path falls back to loopback when omitted.
    /// Production policy reports an omitted address as unsafe even though its
    /// fallback is also loopback-safe.
    pub fn with_bind_address(mut self, address: IpAddr) -> Self {
        self.bind_address = Some(address);
        self
    }

    /// Configure auth policy using environment variables.
    ///
    /// - `RANVIER_AUTH_ENFORCE=1`: require `X-Ranvier-Role` on inspector endpoints.
    ///   The Production profile always requires it.
    /// - `RANVIER_AUTH_REQUIRE_TENANT_INTERNAL=1`: require `X-Ranvier-Tenant` for internal endpoints.
    pub fn with_auth_policy_from_env(mut self) -> Self {
        self.auth_policy = AuthPolicy::from_env();
        self
    }

    /// Toggle role-header enforcement. The Production profile always enforces
    /// it; `false` only affects Development.
    pub fn with_auth_enforcement(mut self, enabled: bool) -> Self {
        self.auth_policy.enforce_headers = enabled;
        self.auth_policy.enforce_headers_valid = true;
        self
    }

    /// Toggle tenant-header requirement for internal endpoints.
    pub fn with_require_tenant_for_internal(mut self, required: bool) -> Self {
        self.auth_policy.require_tenant_for_internal = required;
        self.auth_policy.require_tenant_for_internal_valid = true;
        self
    }

    /// Reload telemetry redaction policy from environment variables.
    ///
    /// Variables:
    /// - `RANVIER_TELEMETRY_REDACT_MODE=off|public|strict`
    /// - `RANVIER_TELEMETRY_REDACT_KEYS=comma,separated,patterns`
    /// - `RANVIER_TELEMETRY_ALLOW_KEYS=comma,separated,keys`
    pub fn with_redaction_policy_from_env(mut self) -> Self {
        self.redaction_policy = TelemetryRedactionPolicy::from_env();
        self
    }

    /// Configure Bearer token authentication for production deployments.
    pub fn with_bearer_token(mut self, token: impl Into<String>) -> Self {
        self.bearer_auth.token = auth::normalize_token(Some(token.into()));
        self
    }

    /// Bind a bearer token to a principal and the highest role it may use.
    ///
    /// A request with this token may send `X-Ranvier-Role` up to `role`
    /// (a higher claim gets 403 `role_exceeds_credential`); without the header
    /// it acts as `role`. The Inspector sets `X-Ranvier-Principal` to
    /// `principal` for handlers and audit. Prefer this over the shared
    /// `with_bearer_token`, whose holders can all claim any role.
    ///
    /// # Panics
    /// If the principal is empty, the token is shorter than 16 bytes, or the
    /// principal or token is already registered.
    pub fn with_principal_credential(
        mut self,
        principal: impl Into<String>,
        role: auth::CredentialRole,
        token: impl Into<String>,
    ) -> Self {
        self.bearer_auth
            .principals
            .push(auth::PrincipalCredential::new(principal, role, token));
        if let Err(reason) = auth::validate_principals(&self.bearer_auth.principals) {
            panic!("invalid Inspector principal credential: {reason}");
        }
        self
    }

    /// Load bearer token from `RANVIER_INSPECTOR_TOKEN` environment variable.
    pub fn with_bearer_token_from_env(mut self) -> Self {
        self.bearer_auth = auth::BearerAuth::from_env();
        self
    }

    /// Register an agent credential (for example `ranvier ops mcp`). Agents
    /// act with the `operator` role, but every write action they request
    /// waits for a person's approval, and they cannot approve.
    ///
    /// # Panics
    /// As [`Inspector::with_principal_credential`].
    pub fn with_agent_credential(
        mut self,
        principal: impl Into<String>,
        token: impl Into<String>,
    ) -> Self {
        self.bearer_auth
            .principals
            .push(auth::PrincipalCredential::agent(principal, token));
        if let Err(reason) = auth::validate_principals(&self.bearer_auth.principals) {
            panic!("invalid Inspector principal credential: {reason}");
        }
        self
    }

    /// Serve the operations routes (`/api/v1/open`, `/api/v1/diagnosis/:id`,
    /// `/api/v1/actions/:id`, `/api/v1/approvals*`) in production as well.
    /// Development always serves them. Production refuses to start with this
    /// unless principal credentials are configured
    /// ([`Inspector::with_principal_credential`]); the other internal routes
    /// stay hidden.
    pub fn with_ops_surface(mut self) -> Self {
        self.ops_surface = true;
        self
    }

    /// How long an action request waits for approval (default 15 minutes).
    pub fn with_approval_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.approval_ttl = ttl;
        self
    }

    /// Keep pending approval requests in `store` instead of this Inspector's
    /// memory, so they survive a restart and are shared by every Inspector
    /// instance that uses the same store (ranvier-runtime's
    /// `PostgresApprovalStore` or `RedisApprovalStore`).
    pub fn with_approval_store(mut self, store: Arc<dyn approval::ApprovalStore>) -> Self {
        self.approval_store = Some(store);
        self
    }

    /// Explicitly allow running the Inspector without Bearer token authentication.
    ///
    /// In release builds, the Inspector will emit a warning at startup if no bearer
    /// token is configured. Call this method to suppress that warning and acknowledge
    /// that the Inspector is intentionally running without authentication.
    ///
    /// **Not recommended for production deployments.** Use `with_bearer_token()` or
    /// `with_bearer_token_from_env()` instead.
    pub fn allow_unauthenticated(mut self) -> Self {
        self.allow_unauthenticated = true;
        self
    }

    /// Configure a persistent trace store for trace history.
    pub fn with_trace_store(mut self, store: Arc<dyn trace_store::TraceStore>) -> Self {
        self.trace_store = Some(store);
        self
    }

    /// Configure the in-memory trace registry ring buffer.
    ///
    /// Controls the maximum number of active and recent traces kept in each
    /// collection and their TTL.
    /// Default: max_traces=10,000, trace_ttl=1h.
    ///
    /// ```rust,ignore
    /// let inspector = Inspector::new(schematic, 9090)
    ///     .with_trace_registry_config(TraceRegistryConfig {
    ///         max_traces: 5_000,
    ///         trace_ttl: std::time::Duration::from_secs(1800), // 30 minutes
    ///     });
    /// ```
    pub fn with_trace_registry_config(mut self, config: TraceRegistryConfig) -> Self {
        self.trace_registry_config = config;
        self
    }

    /// Configure alert hooks for production monitoring.
    pub fn with_alert_dispatcher(mut self, dispatcher: Arc<alert::AlertDispatcher>) -> Self {
        self.alert_dispatcher = Some(dispatcher);
        self
    }

    fn validate_legacy_startup_policy(&self) -> Result<(), std::io::Error> {
        if self.profile == RuntimeProfile::Production
            && self.ops_surface
            && self.bearer_auth.principals.is_empty()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Inspector::with_ops_surface() in prod mode requires principal credentials \
                 (Inspector::with_principal_credential() or RANVIER_INSPECTOR_PRINCIPALS_FILE)",
            ));
        }
        if self.profile == RuntimeProfile::Production
            && self.bearer_auth.principals.is_empty()
            && !self.allow_unauthenticated
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Inspector prod mode requires principal credentials \
                 (Inspector::with_principal_credential() or RANVIER_INSPECTOR_PRINCIPALS_FILE); \
                 the shared bearer token is refused in production since 0.54. \
                 Inspector::allow_unauthenticated() acknowledges running without authentication",
            ));
        }

        Ok(())
    }

    /// Validate the production-aware Inspector policy before any listener or
    /// background task is started.
    pub fn validate(
        self,
        runtime: &ResolvedRuntimeConfig,
    ) -> Result<ValidatedInspector, StartupPolicyError> {
        runtime.validate_startup(&[&self])?;
        Ok(ValidatedInspector { inspector: self })
    }

    fn prepare_runtime_state(&self) -> Result<(), std::io::Error> {
        init_trace_registry(&self.trace_registry_config)?;
        let payload_policy = PAYLOAD_POLICY.get_or_init(|| self.payload_policy);
        if *payload_policy != self.payload_policy {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Inspector payload policy was initialized with a different value",
            ));
        }
        Ok(())
    }

    fn validated_bind_address(&self) -> IpAddr {
        self.bind_address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }

    pub async fn serve(self) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
        self.prepare_runtime_state()?;
        let addr = SocketAddr::new(
            self.bind_address
                .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            self.port,
        );
        let listener = tokio::net::TcpListener::bind(addr).await?;
        self.serve_with_listener_inner(listener).await
    }

    /// Serve Inspector with an explicit cooperative lifecycle owner.
    pub async fn serve_with_cancellation(
        self,
        token: CancellationToken,
    ) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
        self.prepare_runtime_state()?;
        let addr = SocketAddr::new(
            self.bind_address
                .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
            self.port,
        );
        let listener = tokio::net::TcpListener::bind(addr).await?;
        self.serve_with_listener_inner_with_cancellation(listener, Some(token))
            .await
    }

    pub async fn serve_with_listener(
        self,
        listener: tokio::net::TcpListener,
    ) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
        self.prepare_runtime_state()?;
        self.serve_with_listener_inner(listener).await
    }

    /// Serve on a caller-owned listener with cooperative cancellation.
    pub async fn serve_with_listener_and_cancellation(
        self,
        listener: tokio::net::TcpListener,
        token: CancellationToken,
    ) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
        self.prepare_runtime_state()?;
        self.serve_with_listener_inner_with_cancellation(listener, Some(token))
            .await
    }

    async fn serve_with_listener_inner(
        self,
        listener: tokio::net::TcpListener,
    ) -> Result<(), std::io::Error> {
        self.serve_with_listener_inner_with_cancellation(listener, None)
            .await
    }

    async fn serve_with_listener_inner_with_cancellation(
        self,
        listener: tokio::net::TcpListener,
        cancellation: Option<CancellationToken>,
    ) -> Result<(), std::io::Error> {
        let profile = self.profile;
        let mut surface_policy = self.surface_policy;
        surface_policy.expose_ops |= self.ops_surface;
        let mut bearer_auth = self.bearer_auth.clone();
        bearer_auth.refuse_shared_token = profile == RuntimeProfile::Production;
        let bearer_auth_enabled = bearer_auth.is_enabled();

        if profile == RuntimeProfile::Production && bearer_auth.token.is_some() {
            tracing::warn!(
                "Inspector is configured with the shared bearer token in production; it is refused \
                 there since 0.54 (requests with it get 401 shared_token_refused). Use \
                 Inspector::with_principal_credential() or RANVIER_INSPECTOR_PRINCIPALS_FILE."
            );
        }

        // Auth policy enforcement: warn in release builds if no bearer token configured
        if !self.bearer_auth.is_enabled() && !self.allow_unauthenticated {
            #[cfg(not(debug_assertions))]
            tracing::warn!(
                "Inspector started WITHOUT Bearer token authentication. \
                 This is a security risk in production. Configure authentication via \
                 Inspector::with_bearer_token() or Inspector::with_bearer_token_from_env(). \
                 To suppress this warning, call Inspector::allow_unauthenticated()."
            );
            #[cfg(debug_assertions)]
            tracing::info!(
                "Inspector running without authentication (debug build). \
                 For production, configure Bearer token via with_bearer_token()."
            );
        }

        let lifecycle_token = cancellation.map(|token| token.child_token());
        let sockets = Arc::new(SocketLifecycle::new(lifecycle_token.clone()));
        let state = InspectorState {
            sockets: sockets.clone(),
            schematic: self.schematic.clone(),
            public_projection: self.public_projection.clone(),
            internal_projection: self.internal_projection.clone(),
            public_projection_path: self.public_projection_path.clone(),
            internal_projection_path: self.internal_projection_path.clone(),
            profile,
            surface_policy,
            auth_policy: self.auth_policy.effective_for(profile),
            redaction_policy: self.redaction_policy.clone(),
            state_inspector: self.state_inspector,
            diagnosis_request: self.diagnosis_request,
            approvals: self
                .approval_store
                .clone()
                .unwrap_or_else(|| Arc::new(approval::ApprovalQueue::new(self.approval_ttl))),
            approval_ttl: self.approval_ttl,
            dlq_reader: self.dlq_reader,
            relay_state: self.relay_state,
            bearer_auth: bearer_auth.clone(),
            allow_unauthenticated: self.allow_unauthenticated,
            trace_store: self.trace_store,
            alert_dispatcher: self.alert_dispatcher,
        };

        let mut app = Router::new()
            .route("/healthz", get(get_healthz))
            .route("/schematic", get(get_schematic))
            .route("/trace/public", get(get_public_projection))
            .route("/metrics", get(prometheus_metrics_handler));

        if surface_policy.expose_internal {
            app = app
                .route("/debug/resume/:trace_id", axum::routing::post(debug_resume))
                .route("/debug/step/:trace_id", axum::routing::post(debug_step))
                .route("/debug/pause/:trace_id", axum::routing::post(debug_pause))
                .route("/api/v1/state/:trace_id", get(api_get_state))
                .route(
                    "/api/v1/state/:trace_id/resume",
                    axum::routing::post(api_post_resume),
                )
                .route("/trace/internal", get(get_internal_projection))
                .route("/inspector/circuits", get(get_inspector_circuits))
                .route(
                    "/inspector/circuits/:name",
                    get(get_inspector_circuit_by_name),
                )
                .route("/inspector/bus", get(get_inspector_bus))
                .route(
                    "/inspector/timeline/:request_id",
                    get(get_inspector_timeline_by_request_id),
                )
                .route("/api/v1/traces", get(api_get_traces))
                .route("/api/v1/metrics", get(api_get_metrics_all))
                .route("/api/v1/metrics/:circuit", get(api_get_metrics))
                .route("/api/v1/events", get(api_get_events))
                .route("/api/v1/dlq", get(api_get_dlq))
                .route(
                    "/api/v1/breakpoints",
                    get(api_get_breakpoints).post(api_post_breakpoint),
                )
                .route(
                    "/api/v1/breakpoints/:bp_id",
                    axum::routing::delete(api_delete_breakpoint).patch(api_patch_breakpoint),
                )
                .route("/api/v1/stalls", get(api_get_stalls))
                .route("/api/v1/routes", get(api_get_routes))
                .route(
                    "/api/v1/routes/schema",
                    axum::routing::post(api_post_routes_schema),
                )
                .route(
                    "/api/v1/routes/sample",
                    axum::routing::post(api_post_routes_sample),
                )
                .route(
                    "/api/v1/relay",
                    axum::routing::post(api_post_relay)
                        .layer(DefaultBodyLimit::max(2 * 1024 * 1024)),
                )
                .route("/api/v1/traces/stored", get(api_get_stored_traces))
                .route("/api/v1/lineage/:trace_id", get(api_get_lineage))
                .route("/api/v1/traces/diff", get(api_get_trace_diff));
        }

        if surface_policy.expose_ops || surface_policy.expose_internal {
            app = app
                .route("/api/v1/open", get(api_get_open))
                .route("/api/v1/diagnosis/:trace_id", get(api_get_diagnosis))
                .route(
                    "/api/v1/actions/:trace_id",
                    axum::routing::post(api_post_action),
                )
                .route("/api/v1/approvals", get(api_get_approvals))
                .route(
                    "/api/v1/approvals/:id/approve",
                    axum::routing::post(api_post_approve),
                )
                .route(
                    "/api/v1/approvals/:id/reject",
                    axum::routing::post(api_post_reject),
                );
        }

        if surface_policy.expose_events {
            app = app.route("/events", get(ws_handler));
        }

        if surface_policy.expose_quick_view {
            app = app
                .route("/quick-view", get(get_quick_view_html))
                .route("/quick-view/app.js", get(get_quick_view_js))
                .route("/quick-view/styles.css", get(get_quick_view_css));
        }

        let cors_layer = match profile {
            RuntimeProfile::Development => CorsLayer::permissive(),
            RuntimeProfile::Production => CorsLayer::new(),
        };

        let app = app.layer(cors_layer);
        let app = if bearer_auth_enabled {
            app.layer(middleware::from_fn_with_state(
                bearer_auth,
                require_bearer_auth,
            ))
        } else {
            app
        };
        let app = app.with_state(state);
        let addr = listener.local_addr()?;
        tracing::info!("Ranvier Inspector listening on http://{}", addr);

        // Spawn periodic metrics broadcast task. The compatibility path keeps
        // its historical detached loop; the managed path owns and joins it.
        let metrics_task = if surface_policy.expose_events {
            let broadcast_interval = std::env::var("RANVIER_INSPECTOR_METRICS_INTERVAL_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(2000);
            let metrics_token = lifecycle_token.clone();
            Some(tokio::spawn(async move {
                let mut interval =
                    tokio::time::interval(std::time::Duration::from_millis(broadcast_interval));
                loop {
                    if let Some(token) = metrics_token.as_ref() {
                        tokio::select! {
                            biased;
                            _ = token.cancelled() => break,
                            _ = interval.tick() => {}
                        }
                    } else {
                        interval.tick().await;
                    }
                    let snapshots = metrics::snapshot_all();
                    if !snapshots.is_empty() {
                        let msg = serde_json::json!({
                            "type": "metrics",
                            "circuits": snapshots,
                            "timestamp": epoch_ms()
                        })
                        .to_string();
                        let _ = get_sender().send(msg);
                    }

                    // Stall detection piggybacks on the same timer
                    let stalls = stall::detect_stalls();
                    if !stalls.is_empty() {
                        let msg = serde_json::json!({
                            "type": "stall_detected",
                            "stalls": stalls,
                            "timestamp": epoch_ms()
                        })
                        .to_string();
                        let _ = get_sender().send(msg);
                    }
                }
            }))
        } else {
            None
        };

        if let Some(token) = lifecycle_token {
            let shutdown_token = token.clone();
            let result = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    shutdown_token.cancelled().await;
                })
                .await;
            token.cancel(CancellationReason::Explicit);
            sockets.join().await;
            if let Some(task) = metrics_task
                && let Err(error) = task.await
            {
                tracing::warn!(error = %error, "Inspector metrics task join failed");
            }
            result
        } else {
            // Preserve the existing detached metrics-loop behavior for the
            // compatibility entrypoint.
            drop(metrics_task);
            axum::serve(listener, app).await
        }
    }
}

impl StartupPolicyProvider for Inspector {
    fn startup_policy(&self, profile: RuntimeProfile) -> StartupPolicyContribution {
        let component = PolicyComponent::new("inspector");
        let runtime_profile = PolicyField::new("runtime_profile");
        let legacy_mode = PolicyField::new("legacy_mode");
        let bind_explicit = PolicyField::new("bind_explicit");
        let bind_scope = PolicyField::new("bind_scope");
        let bearer_enabled = PolicyField::new("bearer_enabled");
        let unauthenticated_legacy_flag = PolicyField::new("unauthenticated_legacy_flag");
        let cors_permissive = PolicyField::new("cors_permissive");
        let role_header_enforced = PolicyField::new("role_header_enforced");
        let role_header_config_valid = PolicyField::new("role_header_config_valid");
        let tenant_required = PolicyField::new("tenant_required_for_internal");
        let tenant_config_valid = PolicyField::new("tenant_config_valid");
        let trace_max_count = PolicyField::new("trace_collection_max_count");
        let trace_ttl_ms = PolicyField::new("trace_ttl_ms");
        let event_max_count = PolicyField::new("event_max_count");
        let event_ttl_ms = PolicyField::new("event_ttl_ms");
        let payload_capture = PolicyField::new("payload_capture");
        let payload_capture_valid = PolicyField::new("payload_capture_valid");
        let public_redaction = PolicyField::new("public_redaction");
        let redaction_config_valid = PolicyField::new("redaction_config_valid");
        let mut violations = Vec::new();

        if !self.payload_policy_valid {
            violations.push((StartupPolicyCode::ConfigValueInvalid, payload_capture_valid));
        }
        if !self.redaction_policy.valid {
            violations.push((
                StartupPolicyCode::ConfigValueInvalid,
                redaction_config_valid,
            ));
        }
        if !self.auth_policy.enforce_headers_valid {
            violations.push((
                StartupPolicyCode::ConfigValueInvalid,
                role_header_config_valid,
            ));
        }
        if !self.auth_policy.require_tenant_for_internal_valid {
            violations.push((StartupPolicyCode::ConfigValueInvalid, tenant_config_valid));
        }
        if self.legacy_mode == Some(LegacyInspectorMode::Invalid) {
            violations.push((StartupPolicyCode::LegacyModeInvalid, legacy_mode));
        }
        if self.profile != profile
            || matches!(
                self.legacy_mode,
                Some(LegacyInspectorMode::Valid(legacy_profile)) if legacy_profile != profile
            )
        {
            violations.push((StartupPolicyCode::LegacyModeConflict, runtime_profile));
        }

        let is_cors_permissive = self.profile == RuntimeProfile::Development;
        let public_redaction_mode = self
            .redaction_policy
            .mode_for_surface(ProjectionSurface::Public);
        let trace_ttl_value = duration_millis_saturating(self.trace_registry_config.trace_ttl);
        if profile == RuntimeProfile::Production {
            // The shared token is refused in production (0.54); only
            // principal credentials count as authentication here.
            if self.bearer_auth.principals.is_empty() {
                violations.push((StartupPolicyCode::InspectorAuthMissing, bearer_enabled));
            }
            if self.bind_address.is_none() {
                violations.push((StartupPolicyCode::InspectorBindImplicit, bind_explicit));
            }
            if is_cors_permissive {
                violations.push((StartupPolicyCode::InspectorCorsPermissive, cors_permissive));
            }
            if self.trace_registry_config.max_traces == 0 {
                violations.push((
                    StartupPolicyCode::InspectorRetentionUnbounded,
                    trace_max_count,
                ));
            }
            if trace_ttl_value == 0 {
                violations.push((StartupPolicyCode::InspectorRetentionUnbounded, trace_ttl_ms));
            }
            if public_redaction_mode == RedactionMode::Off {
                violations.push((StartupPolicyCode::ConfigValueInvalid, public_redaction));
            }
        }

        let bind_scope_value = match self.bind_address {
            None => "loopback_default",
            Some(address) if address.is_loopback() => "loopback",
            Some(address) if address.is_unspecified() => "wildcard",
            Some(_) => "specified",
        };
        let payload_capture_value = match self.payload_policy {
            payload::PayloadCapturePolicy::Off => "off",
            payload::PayloadCapturePolicy::Hash => "hash",
            payload::PayloadCapturePolicy::Full => "full",
        };
        let public_redaction_value = match public_redaction_mode {
            RedactionMode::Off => "off",
            RedactionMode::Public => "public",
            RedactionMode::Strict => "strict",
        };

        StartupPolicyContribution::new(
            component,
            vec![
                PolicyObservation::new(runtime_profile, PolicyValue::Label(self.profile.as_str())),
                PolicyObservation::new(
                    legacy_mode,
                    PolicyValue::Label(match self.legacy_mode {
                        None => "not_configured",
                        Some(LegacyInspectorMode::Valid(RuntimeProfile::Development)) => {
                            "development"
                        }
                        Some(LegacyInspectorMode::Valid(RuntimeProfile::Production)) => {
                            "production"
                        }
                        Some(LegacyInspectorMode::Invalid) => "invalid",
                    }),
                ),
                PolicyObservation::new(
                    bind_explicit,
                    PolicyValue::Bool(self.bind_address.is_some()),
                ),
                PolicyObservation::new(bind_scope, PolicyValue::Label(bind_scope_value)),
                PolicyObservation::new(
                    bearer_enabled,
                    PolicyValue::Bool(self.bearer_auth.is_enabled()),
                ),
                PolicyObservation::new(
                    unauthenticated_legacy_flag,
                    PolicyValue::Bool(self.allow_unauthenticated),
                ),
                PolicyObservation::new(cors_permissive, PolicyValue::Bool(is_cors_permissive)),
                PolicyObservation::new(
                    role_header_enforced,
                    PolicyValue::Bool(self.auth_policy.effective_for(profile).enforce_headers),
                ),
                PolicyObservation::new(
                    role_header_config_valid,
                    PolicyValue::Bool(self.auth_policy.enforce_headers_valid),
                ),
                PolicyObservation::new(
                    tenant_required,
                    PolicyValue::Bool(self.auth_policy.require_tenant_for_internal),
                ),
                PolicyObservation::new(
                    tenant_config_valid,
                    PolicyValue::Bool(self.auth_policy.require_tenant_for_internal_valid),
                ),
                PolicyObservation::new(
                    trace_max_count,
                    PolicyValue::Count(
                        u64::try_from(self.trace_registry_config.max_traces).unwrap_or(u64::MAX),
                    ),
                ),
                PolicyObservation::new(trace_ttl_ms, PolicyValue::DurationMs(trace_ttl_value)),
                PolicyObservation::new(
                    event_max_count,
                    PolicyValue::Count(
                        u64::try_from(payload::DEFAULT_EVENT_BUFFER_SIZE).unwrap_or(u64::MAX),
                    ),
                ),
                PolicyObservation::new(
                    event_ttl_ms,
                    PolicyValue::DurationMs(payload::DEFAULT_EVENT_TTL_MS),
                ),
                PolicyObservation::new(payload_capture, PolicyValue::Label(payload_capture_value)),
                PolicyObservation::new(
                    payload_capture_valid,
                    PolicyValue::Bool(self.payload_policy_valid),
                ),
                PolicyObservation::new(
                    public_redaction,
                    PolicyValue::Label(public_redaction_value),
                ),
                PolicyObservation::new(
                    redaction_config_valid,
                    PolicyValue::Bool(self.redaction_policy.valid),
                ),
            ],
            violations,
        )
    }
}

fn duration_millis_saturating(duration: std::time::Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// An Inspector whose effective policy was accepted by core before startup.
#[must_use = "call serve() to start the validated Inspector"]
pub struct ValidatedInspector {
    inspector: Inspector,
}

impl ValidatedInspector {
    /// Initialize bounded in-memory state and bind only after policy validation.
    pub async fn serve(self) -> Result<(), std::io::Error> {
        self.inspector.prepare_runtime_state()?;
        let addr = SocketAddr::new(self.inspector.validated_bind_address(), self.inspector.port);
        let listener = tokio::net::TcpListener::bind(addr).await?;
        self.inspector.serve_with_listener_inner(listener).await
    }

    /// Start a validated Inspector with cooperative server/task ownership.
    pub async fn serve_with_cancellation(
        self,
        token: CancellationToken,
    ) -> Result<(), std::io::Error> {
        self.inspector.prepare_runtime_state()?;
        let addr = SocketAddr::new(self.inspector.validated_bind_address(), self.inspector.port);
        let listener = tokio::net::TcpListener::bind(addr).await?;
        self.inspector
            .serve_with_listener_inner_with_cancellation(listener, Some(token))
            .await
    }
}

/// Header the Inspector sets to the authenticated principal. Any client-sent
/// value is removed first, so handlers and audit can trust it.
pub const PRINCIPAL_HEADER: &str = "x-ranvier-principal";

async fn require_bearer_auth(
    State(bearer_auth): State<auth::BearerAuth>,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }

    let authenticated = match bearer_auth.authenticate(request.headers()) {
        Ok(authenticated) => authenticated,
        Err((status, body)) => return (status, body).into_response(),
    };
    let headers = request.headers_mut();
    headers.remove(PRINCIPAL_HEADER);
    if let auth::Authenticated::Principal {
        principal, role, ..
    } = &authenticated
    {
        let claimed = headers
            .get("x-ranvier-role")
            .map(|value| value.to_str().unwrap_or("invalid"));
        let role = match auth::BearerAuth::bound_role(claimed, *role) {
            Ok(role) => role,
            Err((status, body)) => return (status, body).into_response(),
        };
        headers.insert("x-ranvier-role", HeaderValue::from_static(role.as_str()));
        match HeaderValue::from_str(principal) {
            Ok(value) => {
                headers.insert(PRINCIPAL_HEADER, value);
            }
            Err(_) => {
                return policy_error(StatusCode::UNAUTHORIZED, "invalid_principal").into_response();
            }
        }
    }
    request.extensions_mut().insert(authenticated);
    next.run(request).await
}

fn default_public_projection(schematic: &Schematic) -> Value {
    serde_json::json!({
        "service_name": schematic.name,
        "window_start": "1970-01-01T00:00:00Z",
        "window_end": "1970-01-01T00:00:00Z",
        "overall_status": "operational",
        "circuits": [
            {
                "name": schematic.name,
                "status": "operational",
                "success_rate": 1.0,
                "error_rate": 0.0,
                "p95_latency_ms": 0.0
            }
        ]
    })
}

fn default_internal_projection(schematic: &Schematic) -> Value {
    let nodes = schematic
        .nodes
        .iter()
        .map(|n| {
            serde_json::json!({
                "node_id": n.id,
                "label": n.label,
                "kind": node_kind_name(&n.kind),
                "entered_at": "1970-01-01T00:00:00Z",
                "exited_at": "1970-01-01T00:00:00Z",
                "latency_ms": 0.0,
                "outcome_type": "Next",
                "branch_id": Value::Null,
                "error_code": Value::Null,
                "error_category": Value::Null
            })
        })
        .collect::<Vec<_>>();

    serde_json::json!({
        "trace_id": "bootstrap",
        "circuit_id": schematic.id,
        "started_at": "1970-01-01T00:00:00Z",
        "finished_at": "1970-01-01T00:00:00Z",
        "nodes": nodes,
        "summary": {
            "node_count": schematic.nodes.len(),
            "fault_count": 0,
            "branch_count": 0
        }
    })
}

fn node_kind_name(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Ingress => "Ingress",
        NodeKind::Atom => "Atom",
        NodeKind::Synapse => "Synapse",
        NodeKind::Egress => "Egress",
        NodeKind::Subgraph(_) => "Subgraph",
        NodeKind::FanOut => "FanOut",
        NodeKind::FanIn => "FanIn",
        NodeKind::StreamingTransition => "StreamingTransition",
    }
}

fn read_projection_file(path: &str) -> Result<Value, String> {
    let content = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str::<Value>(&content).map_err(|e| e.to_string())
}

fn default_sensitive_patterns() -> Vec<String> {
    vec![
        "password".to_string(),
        "secret".to_string(),
        "token".to_string(),
        "authorization".to_string(),
        "cookie".to_string(),
        "session".to_string(),
        "api_key".to_string(),
        "credit_card".to_string(),
        "ssn".to_string(),
        "email".to_string(),
        "phone".to_string(),
    ]
}

fn parse_csv_lower(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn apply_projection_redaction(
    projection: Value,
    surface: ProjectionSurface,
    policy: &TelemetryRedactionPolicy,
) -> Value {
    let mode = policy.mode_for_surface(surface);
    redact_json_value(projection, mode, policy, None)
}

fn redact_json_value(
    value: Value,
    mode: RedactionMode,
    policy: &TelemetryRedactionPolicy,
    parent_key: Option<&str>,
) -> Value {
    if mode == RedactionMode::Off {
        return value;
    }

    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            let strict_attribute_bag =
                mode == RedactionMode::Strict && parent_key.is_some_and(is_attribute_bag_key);

            for (key, child) in map {
                let lowered = key.to_ascii_lowercase();

                if strict_attribute_bag && !policy.allow_keys.contains(&lowered) {
                    if policy.is_sensitive_key(&lowered) {
                        out.insert(key, Value::String("[REDACTED]".to_string()));
                    }
                    continue;
                }

                if policy.is_sensitive_key(&lowered) {
                    out.insert(key, Value::String("[REDACTED]".to_string()));
                    continue;
                }

                out.insert(
                    key.clone(),
                    redact_json_value(child, mode, policy, Some(&key)),
                );
            }
            Value::Object(out)
        }
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(|v| redact_json_value(v, mode, policy, parent_key))
                .collect(),
        ),
        other => other,
    }
}

fn is_attribute_bag_key(key: &str) -> bool {
    let lowered = key.to_ascii_lowercase();
    lowered == "attributes" || lowered.ends_with("_attributes")
}

async fn debug_resume(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    if let Some(debug) = get_debug_control_for_trace(&trace_id) {
        debug.resume();
        Ok(StatusCode::OK)
    } else {
        Ok(StatusCode::NOT_FOUND)
    }
}

async fn debug_step(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    if let Some(debug) = get_debug_control_for_trace(&trace_id) {
        debug.step();
        Ok(StatusCode::OK)
    } else {
        Ok(StatusCode::NOT_FOUND)
    }
}

async fn debug_pause(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    if let Some(debug) = get_debug_control_for_trace(&trace_id) {
        debug.pause();
        Ok(StatusCode::OK)
    } else {
        Ok(StatusCode::NOT_FOUND)
    }
}

/// `GET /api/v1/open`: one page of open (not completed) traces of this
/// circuit. Same access rule as the state endpoint (operator or above).
async fn api_get_open(
    headers: HeaderMap,
    axum::extract::Query(request): axum::extract::Query<OpenTraceRequest>,
    State(state): State<InspectorState>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => inspector.list_open(&request).await,
        None => Err(StateQueryError::NotConfigured),
    };
    let circuit = schematic_snapshot(&state).name;
    match result {
        Ok(page) => {
            let mut body = serde_json::json!({
                "kind": "inspector.open.v1",
                "circuit": circuit,
            });
            if let (Some(body), Value::Object(page)) = (body.as_object_mut(), page) {
                body.extend(page);
            }
            Ok(Json(body).into_response())
        }
        Err(error) => {
            if matches!(error, StateQueryError::StoreUnavailable { .. }) {
                tracing::warn!(code = error.code(), "Inspector open-trace query failed");
            }
            Ok((
                error.status(),
                Json(serde_json::json!({
                    "kind": "inspector.open.error.v1",
                    "error": error.code(),
                })),
            )
                .into_response())
        }
    }
}

/// `GET /api/v1/diagnosis/:trace_id`: read-only `ranvier.diagnosis.v1`.
/// The fault payload is omitted unless enabled, and redacted when sent.
async fn api_get_diagnosis(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => {
            inspector
                .diagnose(&trace_id, &state.diagnosis_request)
                .await
        }
        None => Err(StateQueryError::NotConfigured),
    };
    match result {
        Ok(mut diagnosis) => {
            if let Some(fault) = diagnosis.get_mut("fault") {
                if !state.diagnosis_request.include_fault {
                    *fault = Value::Null;
                } else if !fault.is_null() {
                    // Public-surface rules: sensitive keys are masked unless
                    // RANVIER_TELEMETRY_REDACT_MODE explicitly says otherwise.
                    *fault = apply_projection_redaction(
                        fault.take(),
                        ProjectionSurface::Public,
                        &state.redaction_policy,
                    );
                }
            }
            Ok(Json(diagnosis).into_response())
        }
        Err(error) => {
            if matches!(
                error,
                StateQueryError::StoreUnavailable { .. } | StateQueryError::Invalid { .. }
            ) {
                tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector diagnosis failed");
            }
            Ok((
                error.status(),
                Json(serde_json::json!({
                    "kind": "inspector.diagnosis.error.v1",
                    "error": error.code(),
                    "trace_id": trace_id,
                })),
            )
                .into_response())
        }
    }
}

async fn api_get_state(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    let result = match state.state_inspector.as_ref() {
        Some(inspector) => inspector.get_state(&trace_id).await,
        None => Err(StateQueryError::NotConfigured),
    };
    match result {
        Ok(snapshot) => Ok(Json(serde_json::json!({
            "kind": "inspector.state.v1",
            "trace_id": trace_id,
            "revision": snapshot.revision,
            "reconciliation": snapshot.reconciliation,
            "live": live_debug_state(&trace_id),
            "trace": snapshot.trace,
        }))
        .into_response()),
        Err(error) => {
            // The reason can carry store details (hosts, statements); like
            // the runtime's persistence logs, only the code is logged.
            if matches!(
                error,
                StateQueryError::StoreUnavailable { .. } | StateQueryError::Invalid { .. }
            ) {
                tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector state query failed");
            }
            // `live` needs no store, so it is reported on failures as well.
            Ok((
                error.status(),
                Json(serde_json::json!({
                    "kind": "inspector.state.error.v1",
                    "error": error.code(),
                    "trace_id": trace_id,
                    "live": live_debug_state(&trace_id),
                })),
            )
                .into_response())
        }
    }
}

/// The live debugger registration of a trace in this process. Separate from
/// the stored state: `not_registered` does not mean the trace has finished
/// (an application registers its `DebugControl` with
/// [`register_debug_control`]). `pause_requested` means a pause or step was
/// accepted and has not yet been taken at a node.
fn live_debug_state(trace_id: &str) -> &'static str {
    match get_debug_control_for_trace(trace_id) {
        Some(control) => match control.state() {
            ranvier_core::debug::DebugState::Paused => "paused",
            ranvier_core::debug::DebugState::Running if control.pause_requested() => {
                "pause_requested"
            }
            ranvier_core::debug::DebugState::Running => "running",
        },
        None => "not_registered",
    }
}

#[derive(Deserialize)]
struct ResumePayload {
    target_node: String,
    #[allow(dead_code)]
    force: bool,
    payload_override: Option<Value>,
    /// The `revision` the caller read from `inspector.state.v1`. With it, a
    /// caller whose reply was lost can tell from a fresh state query whether
    /// its intervention was recorded (D-M428-1).
    #[serde(default)]
    expected_revision: Option<u64>,
}

struct RequireInternalAccess;

#[async_trait]
impl FromRequestParts<InspectorState> for RequireInternalAccess {
    type Rejection = (StatusCode, Json<Value>);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &InspectorState,
    ) -> Result<Self, Self::Rejection> {
        ensure_internal_access(&parts.headers, &state.auth_policy)?;
        state.bearer_auth.validate(&parts.headers)?;
        Ok(Self)
    }
}

async fn api_post_resume(
    _access: RequireInternalAccess,
    authenticated: Option<axum::Extension<auth::Authenticated>>,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
    Json(payload): Json<ResumePayload>,
) -> impl IntoResponse {
    let principal = principal_of(authenticated.as_ref().map(|e| &e.0)).map(|(name, _)| name);
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => {
            inspector
                .force_resume_as(
                    &trace_id,
                    &payload.target_node,
                    payload.payload_override,
                    payload.expected_revision,
                    principal.as_deref(),
                )
                .await
        }
        None => Err(InterventionError::NotConfigured),
    };
    match result {
        // Recorded, not resumed: a worker applies it when it next loads the trace.
        Ok(revision) => Json(serde_json::json!({
            "kind": "inspector.intervention.v1",
            "trace_id": trace_id,
            "target_node": payload.target_node,
            "expected_event_sequence": revision,
        }))
        .into_response(),
        Err(error) => {
            if matches!(error, InterventionError::StoreUnavailable { .. }) {
                tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector intervention failed");
            }
            let mut body = serde_json::json!({
                "kind": "inspector.intervention.error.v1",
                "error": error.code(),
                "trace_id": trace_id,
            });
            match &error {
                InterventionError::StaleRevision { expected, actual } => {
                    body["expected_revision"] = (*expected).into();
                    body["revision"] = (*actual).into();
                }
                InterventionError::AlreadyBound { revision } => {
                    body["revision"] = (*revision).into();
                }
                _ => {}
            }
            (error.status(), Json(body)).into_response()
        }
    }
}

fn principal_of(authenticated: Option<&auth::Authenticated>) -> Option<(String, bool)> {
    match authenticated {
        Some(auth::Authenticated::Principal {
            principal, agent, ..
        }) => Some((principal.clone(), *agent)),
        _ => None,
    }
}

fn require_principal(
    authenticated: Option<&axum::Extension<auth::Authenticated>>,
) -> Result<(String, bool), Response> {
    principal_of(authenticated.map(|e| &e.0)).ok_or_else(|| {
        (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "kind": "inspector.action.error.v1",
                "error": "principal_required",
                "message": "write actions need a principal credential (with_principal_credential)"
            })),
        )
            .into_response()
    })
}

fn action_error_response(trace_id: &str, error: ActionError) -> Response {
    if matches!(error, ActionError::StoreUnavailable { .. }) {
        tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector action failed");
    }
    (error.status(), Json(error.body(trace_id))).into_response()
}

/// `POST /api/v1/actions/:trace_id`: dry run, request approval, or apply.
async fn api_post_action(
    _access: RequireInternalAccess,
    authenticated: Option<axum::Extension<auth::Authenticated>>,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
    Json(mut request): Json<ActionRequest>,
) -> Response {
    let Some(inspector) = state.state_inspector.clone() else {
        return action_error_response(&trace_id, ActionError::NotConfigured);
    };
    request.rerun_safe = state.diagnosis_request.rerun_safe.clone();
    request.approver = None;
    if request.dry_run {
        request.operator = principal_of(authenticated.as_ref().map(|e| &e.0)).map(|(name, _)| name);
        return match inspector.act(&trace_id, &request).await {
            Ok(plan) => Json(plan).into_response(),
            Err(error) => action_error_response(&trace_id, error),
        };
    }
    let (principal, agent) = match require_principal(authenticated.as_ref()) {
        Ok(found) => found,
        Err(response) => return response,
    };
    request.operator = Some(principal.clone());
    let mut planning = request.clone();
    planning.dry_run = true;
    let plan = match inspector.act(&trace_id, &planning).await {
        Ok(plan) => plan,
        Err(error) => return action_error_response(&trace_id, error),
    };
    let needs_approval = plan["needs_approval"].as_bool().unwrap_or(true);
    if needs_approval || agent {
        let now = epoch_ms();
        let pending =
            approval::PendingApproval::new(&trace_id, &request, plan, now, state.approval_ttl);
        return match state.approvals.insert(pending.clone(), now).await {
            Ok(()) => {
                tracing::info!(trace_id = %trace_id, approval_id = %pending.id, requested_by = %principal, "Inspector action waits for approval");
                (
                    StatusCode::ACCEPTED,
                    Json(serde_json::json!({
                        "kind": "inspector.approval.v1",
                        "status": "pending_approval",
                        "approval": pending,
                    })),
                )
                    .into_response()
            }
            Err(error) => (
                error.status(),
                Json(serde_json::json!({
                    "kind": "inspector.approval.error.v1",
                    "error": error.code(),
                })),
            )
                .into_response(),
        };
    }
    match inspector.act(&trace_id, &request).await {
        Ok(result) => {
            tracing::info!(trace_id = %trace_id, operator = %principal, "Inspector action applied");
            Json(result).into_response()
        }
        Err(error) => action_error_response(&trace_id, error),
    }
}

/// `GET /api/v1/approvals`: pending action requests.
async fn api_get_approvals(
    _access: RequireInternalAccess,
    State(state): State<InspectorState>,
) -> Response {
    match state.approvals.pending(epoch_ms()).await {
        Ok(approvals) => Json(serde_json::json!({
            "kind": "inspector.approvals.v1",
            "approvals": approvals,
        }))
        .into_response(),
        Err(error) => (
            error.status(),
            Json(serde_json::json!({
                "kind": "inspector.approval.error.v1",
                "error": error.code(),
            })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct ApprovePayload {
    hash: String,
}

/// `POST /api/v1/approvals/:id/approve`: a second person applies the action.
async fn api_post_approve(
    _access: RequireInternalAccess,
    authenticated: Option<axum::Extension<auth::Authenticated>>,
    AxPath(id): AxPath<String>,
    State(state): State<InspectorState>,
    Json(payload): Json<ApprovePayload>,
) -> Response {
    let (approver, agent) = match require_principal(authenticated.as_ref()) {
        Ok(found) => found,
        Err(response) => return response,
    };
    let taken = if agent {
        Err(approval::ApprovalError::AgentCannotApprove)
    } else {
        state
            .approvals
            .take(&id, &approver, &payload.hash, epoch_ms())
            .await
    };
    let pending = match taken {
        Ok(pending) => pending,
        Err(error) => {
            return (
                error.status(),
                Json(serde_json::json!({
                    "kind": "inspector.approval.error.v1",
                    "error": error.code(),
                    "approval_id": id,
                })),
            )
                .into_response();
        }
    };
    let Some(inspector) = state.state_inspector.clone() else {
        return action_error_response(&pending.trace_id, ActionError::NotConfigured);
    };
    let mut request = pending.to_request();
    request.rerun_safe = state.diagnosis_request.rerun_safe.clone();
    request.dry_run = false;
    request.approver = Some(approver.clone());
    match inspector.act(&pending.trace_id, &request).await {
        Ok(mut result) => {
            tracing::info!(trace_id = %pending.trace_id, approval_id = %id, approver = %approver, "Inspector action approved and applied");
            result["approval_id"] = id.into();
            Json(result).into_response()
        }
        Err(error) => action_error_response(&pending.trace_id, error),
    }
}

/// `POST /api/v1/approvals/:id/reject`: withdraw or reject a request.
async fn api_post_reject(
    _access: RequireInternalAccess,
    authenticated: Option<axum::Extension<auth::Authenticated>>,
    AxPath(id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Response {
    let (principal, _) = match require_principal(authenticated.as_ref()) {
        Ok(found) => found,
        Err(response) => return response,
    };
    match state.approvals.remove(&id).await {
        Ok(pending) => {
            tracing::info!(trace_id = %pending.trace_id, approval_id = %id, by = %principal, "Inspector action request rejected");
            Json(serde_json::json!({
                "kind": "inspector.approval.v1",
                "status": "rejected",
                "approval_id": id,
                "rejected_by": principal,
            }))
            .into_response()
        }
        Err(error) => (
            error.status(),
            Json(serde_json::json!({
                "kind": "inspector.approval.error.v1",
                "error": error.code(),
                "approval_id": id,
            })),
        )
            .into_response(),
    }
}

async fn api_get_traces(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let traces = get_trace_registry()
        .lock()
        .map(|r| r.list_all())
        .unwrap_or_default();
    Ok(inspector_envelope(
        "inspector.traces.v1",
        serde_json::json!({
            "count": traces.len(),
            "traces": traces
        }),
    ))
}

async fn api_get_metrics(
    headers: HeaderMap,
    AxPath(circuit): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    match metrics::snapshot_circuit(&circuit) {
        Some(snap) => Ok(inspector_envelope(
            "inspector.metrics.v1",
            serde_json::json!(snap),
        )),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "No metrics for circuit", "circuit": circuit })),
        )),
    }
}

async fn api_get_metrics_all(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let snapshots = metrics::snapshot_all();
    Ok(inspector_envelope(
        "inspector.metrics.v1",
        serde_json::json!({
            "count": snapshots.len(),
            "circuits": snapshots
        }),
    ))
}

/// Prometheus exposition format endpoint — `GET /metrics`.
///
/// Protected by BearerAuth when configured. Returns per-node execution
/// metrics (invocations, errors, throughput, latency percentiles) and
/// active trace count in Prometheus text format.
async fn prometheus_metrics_handler(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<impl IntoResponse, (StatusCode, Json<Value>)> {
    state.bearer_auth.validate(&headers)?;
    let body = prometheus::render();
    Ok(([(header::CONTENT_TYPE, prometheus::CONTENT_TYPE)], body))
}

async fn api_get_events(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let events = payload::list_events(200);
    Ok(inspector_envelope(
        "inspector.events.v1",
        serde_json::json!({
            "count": events.len(),
            "events": events
        }),
    ))
}

async fn api_get_dlq(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    match &state.dlq_reader {
        Some(reader) => {
            let letters = reader
                .list_dead_letters(None, 100)
                .await
                .unwrap_or_default();
            let count = reader.count_dead_letters().await.unwrap_or(0);
            Ok(inspector_envelope(
                "inspector.dlq.v1",
                serde_json::json!({
                    "total": count,
                    "items": letters
                }),
            ))
        }
        None => Ok(inspector_envelope(
            "inspector.dlq.v1",
            serde_json::json!({
                "total": 0,
                "items": [],
                "note": "No DLQ reader configured"
            }),
        )),
    }
}

async fn api_get_breakpoints(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let bps = breakpoint::list_breakpoints();
    Ok(inspector_envelope(
        "inspector.breakpoints.v1",
        serde_json::json!({
            "count": bps.len(),
            "breakpoints": bps
        }),
    ))
}

#[derive(Deserialize)]
struct CreateBreakpointPayload {
    node_id: String,
    condition: Option<String>,
}

async fn api_post_breakpoint(
    headers: HeaderMap,
    State(state): State<InspectorState>,
    Json(body): Json<CreateBreakpointPayload>,
) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let bp = breakpoint::add_breakpoint(body.node_id, body.condition);
    Ok((
        StatusCode::CREATED,
        inspector_envelope("inspector.breakpoint.v1", serde_json::json!(bp)),
    ))
}

async fn api_delete_breakpoint(
    headers: HeaderMap,
    AxPath(bp_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    if breakpoint::remove_breakpoint(&bp_id) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(policy_error(StatusCode::NOT_FOUND, "breakpoint_not_found"))
    }
}

#[derive(Deserialize)]
struct PatchBreakpointPayload {
    enabled: Option<bool>,
    condition: Option<Option<String>>,
}

async fn api_patch_breakpoint(
    headers: HeaderMap,
    AxPath(bp_id): AxPath<String>,
    State(state): State<InspectorState>,
    Json(body): Json<PatchBreakpointPayload>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    match breakpoint::update_breakpoint(&bp_id, body.enabled, body.condition) {
        Some(bp) => Ok(inspector_envelope(
            "inspector.breakpoint.v1",
            serde_json::json!(bp),
        )),
        None => Err(policy_error(StatusCode::NOT_FOUND, "breakpoint_not_found")),
    }
}

async fn api_get_stalls(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let stalls = stall::detect_stalls();
    Ok(inspector_envelope(
        "inspector.stalls.v1",
        serde_json::json!({
            "count": stalls.len(),
            "stalls": stalls
        }),
    ))
}

static DEBUG_REGISTRY: OnceLock<Arc<Mutex<HashMap<String, DebugControl>>>> = OnceLock::new();

fn get_debug_registry() -> Arc<Mutex<HashMap<String, DebugControl>>> {
    DEBUG_REGISTRY
        .get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
        .clone()
}

pub fn get_debug_control_for_trace(trace_id: &str) -> Option<DebugControl> {
    with_debug_registry(|registry| registry.get(trace_id).cloned())
}

pub fn register_debug_control(trace_id: String, control: DebugControl) {
    with_debug_registry(|registry| {
        registry.insert(trace_id, control);
    });
}

/// Registers `control` under `trace_id` unless a control is already registered
/// there; returns whether it was registered. One lock, so two callers cannot
/// both register.
pub fn register_debug_control_if_absent(trace_id: &str, control: &DebugControl) -> bool {
    with_debug_registry(|registry| {
        if registry.contains_key(trace_id) {
            return false;
        }
        registry.insert(trace_id.to_string(), control.clone());
        true
    })
}

/// Removes the registration under `trace_id` only if it is `control` itself,
/// so a caller never removes a control that someone else registered.
pub fn unregister_debug_control_if_same(trace_id: &str, control: &DebugControl) {
    with_debug_registry(|registry| {
        if registry
            .get(trace_id)
            .is_some_and(|registered| registered.same_as(control))
        {
            registry.remove(trace_id);
        }
    });
}

pub fn unregister_debug_control(trace_id: &str) {
    with_debug_registry(|registry| {
        registry.remove(trace_id);
    });
}

fn with_debug_registry<R>(op: impl FnOnce(&mut HashMap<String, DebugControl>) -> R) -> R {
    let registry = get_debug_registry();
    match registry.lock() {
        Ok(mut guard) => op(&mut guard),
        Err(poisoned) => {
            tracing::warn!("Inspector debug registry lock was poisoned; recovering registry");
            let mut guard = poisoned.into_inner();
            op(&mut guard)
        }
    }
}

#[derive(Clone)]
struct InspectorState {
    sockets: Arc<SocketLifecycle>,
    schematic: Arc<Mutex<Schematic>>,
    public_projection: Arc<Mutex<Option<Value>>>,
    internal_projection: Arc<Mutex<Option<Value>>>,
    public_projection_path: Option<String>,
    internal_projection_path: Option<String>,
    profile: RuntimeProfile,
    surface_policy: SurfacePolicy,
    auth_policy: AuthPolicy,
    redaction_policy: TelemetryRedactionPolicy,
    state_inspector: Option<Arc<dyn StateInspector>>,
    diagnosis_request: DiagnoseRequest,
    approvals: Arc<dyn approval::ApprovalStore>,
    approval_ttl: std::time::Duration,
    dlq_reader: Option<Arc<dyn DlqReader>>,
    relay_state: Option<relay::RelayState>,
    bearer_auth: auth::BearerAuth,
    allow_unauthenticated: bool,
    trace_store: Option<Arc<dyn trace_store::TraceStore>>,
    #[allow(dead_code)]
    alert_dispatcher: Option<Arc<alert::AlertDispatcher>>,
}

fn schematic_snapshot(state: &InspectorState) -> Schematic {
    match state.schematic.lock() {
        Ok(schematic) => schematic.clone(),
        Err(poisoned) => {
            tracing::warn!("Inspector schematic lock was poisoned; recovering schematic snapshot");
            poisoned.into_inner().clone()
        }
    }
}

pub fn layer() -> InspectorLayer {
    InspectorLayer
}

/// Per-span data stored in span extensions by InspectorLayer.
struct SpanData {
    node_id: Option<String>,
    resource_type: Option<String>,
    circuit: Option<String>,
    outcome_kind: Option<String>,
    outcome_target: Option<String>,
    entered_at: Option<Instant>,
    duration_ms: Option<u64>,
    trace_id: Option<String>,
}

impl SpanData {
    fn from_visitor(v: SpanFieldExtractor) -> Self {
        Self {
            node_id: v.node_id,
            resource_type: v.resource_type,
            circuit: v.circuit,
            outcome_kind: v.outcome_kind,
            outcome_target: v.outcome_target,
            entered_at: None,
            duration_ms: None,
            trace_id: None,
        }
    }

    fn update_from_visitor(&mut self, v: SpanFieldExtractor) {
        if let Some(val) = v.node_id {
            self.node_id = Some(val);
        }
        if let Some(val) = v.resource_type {
            self.resource_type = Some(val);
        }
        if let Some(val) = v.circuit {
            self.circuit = Some(val);
        }
        if let Some(val) = v.outcome_kind {
            self.outcome_kind = Some(val);
        }
        if let Some(val) = v.outcome_target {
            self.outcome_target = Some(val);
        }
    }
}

struct SpanFieldExtractor {
    node_id: Option<String>,
    resource_type: Option<String>,
    circuit: Option<String>,
    outcome_kind: Option<String>,
    outcome_target: Option<String>,
    /// `ranvier.trace_id` on a Circuit span: the application's trace id.
    trace_id: Option<String>,
}

impl SpanFieldExtractor {
    fn new() -> Self {
        Self {
            trace_id: None,
            node_id: None,
            resource_type: None,
            circuit: None,
            outcome_kind: None,
            outcome_target: None,
        }
    }
}

impl tracing::field::Visit for SpanFieldExtractor {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "ranvier.node" => self.node_id = Some(value.to_string()),
            "ranvier.resource_type" => self.resource_type = Some(value.to_string()),
            "ranvier.circuit" => self.circuit = Some(value.to_string()),
            "ranvier.trace_id" if !value.is_empty() => self.trace_id = Some(value.to_string()),
            "ranvier.outcome_kind" => self.outcome_kind = Some(value.to_string()),
            "ranvier.outcome_target" => self.outcome_target = Some(value.to_string()),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        // For %Display fields, the Debug impl delegates to Display
        let s = format!("{value:?}");
        match field.name() {
            "ranvier.node" => self.node_id = Some(s),
            "ranvier.resource_type" => self.resource_type = Some(s),
            "ranvier.circuit" => self.circuit = Some(s),
            "ranvier.trace_id" if !s.is_empty() => self.trace_id = Some(s),
            "ranvier.outcome_kind" => self.outcome_kind = Some(s),
            "ranvier.outcome_target" => self.outcome_target = Some(s),
            _ => {}
        }
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub struct InspectorLayer;

impl<S> Layer<S> for InspectorLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &tracing::span::Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let name = span.name();
            if name == "Node" || name == "Circuit" || name == "NodeRetry" {
                let mut extractor = SpanFieldExtractor::new();
                attrs.record(&mut extractor);
                let requested = extractor.trace_id.take();
                let mut data = SpanData::from_visitor(extractor);
                if name == "Circuit"
                    && let Some(circuit) = data.circuit.clone()
                    && let Ok(mut registry) = get_trace_registry().lock()
                {
                    data.trace_id = registry.register(circuit, requested);
                }
                span.extensions_mut().insert(data);
            }
        }
    }

    fn on_record(&self, id: &Id, values: &tracing::span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let name = span.name();
            if name == "Node" || name == "Circuit" || name == "NodeRetry" {
                let mut extractor = SpanFieldExtractor::new();
                values.record(&mut extractor);
                if let Some(data) = span.extensions_mut().get_mut::<SpanData>() {
                    data.update_from_visitor(extractor);
                    if name == "Circuit"
                        && data.trace_id.is_none()
                        && let Some(circuit) = data.circuit.clone()
                        && let Ok(mut registry) = get_trace_registry().lock()
                    {
                        data.trace_id = registry.register(circuit, None);
                    }
                }
            }
        }
    }

    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let metadata = event.metadata();
        if metadata.target() == "ranvier.debugger" {
            let mut fields = HashMap::new();
            let mut visitor = FieldVisitor {
                fields: &mut fields,
            };
            event.record(&mut visitor);

            if let (Some(trace_id), Some(node_id)) = (fields.get("trace_id"), fields.get("node_id"))
            {
                let msg = serde_json::json!({
                    "type": "node_paused",
                    "trace_id": trace_id,
                    "node_id": node_id,
                    "timestamp": epoch_ms()
                })
                .to_string();
                let _ = get_sender().send(msg);
            }
            return;
        }

        if metadata.target().starts_with("ranvier") {
            let mut fields = HashMap::new();
            let mut visitor = FieldVisitor {
                fields: &mut fields,
            };
            event.record(&mut visitor);

            let msg = serde_json::json!({
                "type": "event",
                "target": metadata.target(),
                "level": format!("{}", metadata.level()),
                "fields": fields,
                "timestamp": epoch_ms()
            })
            .to_string();
            let _ = get_sender().send(msg);
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let name = span.name();
            if name == "Node" || name == "Circuit" {
                let mut extensions = span.extensions_mut();
                if let Some(data) = extensions.get_mut::<SpanData>() {
                    data.entered_at = Some(Instant::now());

                    if name == "Node" {
                        let msg = serde_json::json!({
                            "type": "node_enter",
                            "node_id": data.node_id,
                            "resource_type": data.resource_type,
                            "timestamp": epoch_ms()
                        })
                        .to_string();
                        let _ = get_sender().send(msg);

                        // Register for stall detection
                        if let Some(node_id) = &data.node_id {
                            let circuit_name = data.circuit.clone().unwrap_or_default();
                            stall::register_node(
                                format!("{:?}", id),
                                node_id.clone(),
                                circuit_name,
                            );
                        }
                    }
                }
            }
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let name = span.name();
            if name == "Node" || name == "Circuit" {
                let mut extensions = span.extensions_mut();
                if let Some(data) = extensions.get_mut::<SpanData>() {
                    // Store duration for use in on_close (outcome fields not yet recorded)
                    data.duration_ms = data.entered_at.map(|t| t.elapsed().as_millis() as u64);
                }
            }
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(&id) {
            let name = span.name();
            if name == "Node" {
                // Unregister from stall detector
                stall::unregister_node(&format!("{:?}", id));

                let extensions = span.extensions();
                if let Some(data) = extensions.get::<SpanData>() {
                    let duration = data.duration_ms.unwrap_or(0);
                    let is_error = data.outcome_kind.as_deref() == Some("Fault");

                    let msg = serde_json::json!({
                        "type": "node_exit",
                        "node_id": data.node_id,
                        "resource_type": data.resource_type,
                        "outcome_type": data.outcome_kind,
                        "outcome_target": data.outcome_target,
                        "duration_ms": duration,
                        "timestamp": epoch_ms()
                    })
                    .to_string();
                    let _ = get_sender().send(msg);

                    // Record metrics — resolve parent circuit name
                    let circuit_name = span.parent().and_then(|p| {
                        p.extensions()
                            .get::<SpanData>()
                            .and_then(|d| d.circuit.clone())
                    });
                    if let Some(node_id) = &data.node_id {
                        metrics::record_global_node_exit(
                            circuit_name.as_deref().unwrap_or("default"),
                            node_id,
                            duration,
                            is_error,
                        );
                    }

                    // Record event in ring buffer
                    payload::record_event(payload::CapturedEvent {
                        timestamp: epoch_ms(),
                        event_type: "node_exit".to_string(),
                        node_id: data.node_id.clone(),
                        circuit: circuit_name,
                        duration_ms: Some(duration),
                        outcome_type: data.outcome_kind.clone(),
                        payload_hash: None,
                        payload_json: None,
                    });
                }
            } else if name == "Circuit" {
                let extensions = span.extensions();
                if let Some(data) = extensions.get::<SpanData>() {
                    let msg = serde_json::json!({
                        "type": "circuit_exit",
                        "circuit": data.circuit,
                        "outcome_type": data.outcome_kind,
                        "outcome_target": data.outcome_target,
                        "duration_ms": data.duration_ms.unwrap_or(0),
                        "timestamp": epoch_ms()
                    })
                    .to_string();
                    let _ = get_sender().send(msg);

                    // Complete trace in registry
                    if let Some(trace_id) = &data.trace_id {
                        if let Ok(mut registry) = get_trace_registry().lock() {
                            registry.complete(
                                trace_id,
                                data.outcome_kind.clone(),
                                data.duration_ms,
                            );
                        }
                    }

                    // Record circuit event
                    payload::record_event(payload::CapturedEvent {
                        timestamp: epoch_ms(),
                        event_type: "circuit_exit".to_string(),
                        node_id: None,
                        circuit: data.circuit.clone(),
                        duration_ms: data.duration_ms,
                        outcome_type: data.outcome_kind.clone(),
                        payload_hash: None,
                        payload_json: None,
                    });
                }
            }
        }
    }
}

struct FieldVisitor<'a> {
    fields: &'a mut HashMap<String, String>,
}

impl<'a> tracing::field::Visit for FieldVisitor<'a> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.fields
            .insert(field.name().to_string(), format!("{:?}", value));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.fields
            .insert(field.name().to_string(), value.to_string());
    }
}

async fn get_healthz(State(state): State<InspectorState>) -> Json<Value> {
    let relay_policy = state
        .relay_state
        .as_ref()
        .map(|relay| {
            serde_json::json!({
                "enabled": true,
                "timeout_ms": relay.config.timeout_ms,
                "max_concurrent": relay.config.max_concurrent
            })
        })
        .unwrap_or_else(|| {
            serde_json::json!({
                "enabled": false
            })
        });

    inspector_envelope(
        "inspector.health.v1",
        serde_json::json!({
            "status": "ok",
            "mode": profile_label(state.profile),
            "auth": {
                "bearer_enabled": state.bearer_auth.is_enabled(),
                "shared_token": state.bearer_auth.token.is_some(),
                "principal_credentials": state.bearer_auth.principals.len(),
                "allow_unauthenticated": state.allow_unauthenticated,
                "role_header_enforced": state.auth_policy.enforce_headers,
                "tenant_required_for_internal": state.auth_policy.require_tenant_for_internal
            },
            "cors": {
                "policy": match state.profile {
                    RuntimeProfile::Development => "permissive",
                    RuntimeProfile::Production => "no_permissive_headers"
                }
            },
            "routes": {
                "public": true,
                "internal": state.surface_policy.expose_internal,
                "events": state.surface_policy.expose_events,
                "quick_view": state.surface_policy.expose_quick_view,
                "ops": state.surface_policy.expose_ops || state.surface_policy.expose_internal
            },
            "relay": relay_policy
        }),
    )
}

async fn get_schematic(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Schematic>, (StatusCode, Json<Value>)> {
    ensure_public_access(&headers, &state.auth_policy)?;
    Ok(Json(schematic_snapshot(&state)))
}

async fn get_public_projection(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_public_access(&headers, &state.auth_policy)?;
    if let Some(path) = &state.public_projection_path
        && let Ok(v) = read_projection_file(path)
    {
        return Ok(Json(apply_projection_redaction(
            v,
            ProjectionSurface::Public,
            &state.redaction_policy,
        )));
    }

    let projection = state
        .public_projection
        .lock()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or(Value::Null);
    Ok(Json(apply_projection_redaction(
        projection,
        ProjectionSurface::Public,
        &state.redaction_policy,
    )))
}

async fn get_internal_projection(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    if let Some(path) = &state.internal_projection_path
        && let Ok(v) = read_projection_file(path)
    {
        return Ok(Json(apply_projection_redaction(
            v,
            ProjectionSurface::Internal,
            &state.redaction_policy,
        )));
    }

    let projection = state
        .internal_projection
        .lock()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or(Value::Null);
    Ok(Json(apply_projection_redaction(
        projection,
        ProjectionSurface::Internal,
        &state.redaction_policy,
    )))
}

fn inspector_envelope(kind: &'static str, data: Value) -> Json<Value> {
    Json(serde_json::json!({
        "api_version": INSPECTOR_API_VERSION,
        "kind": kind,
        "data": data
    }))
}

fn load_internal_projection_value(state: &InspectorState) -> Value {
    if let Some(path) = &state.internal_projection_path
        && let Ok(v) = read_projection_file(path)
    {
        return v;
    }
    state
        .internal_projection
        .lock()
        .ok()
        .and_then(|v| v.clone())
        .unwrap_or(Value::Null)
}

fn latest_trace_from_projection(projection: &Value) -> Option<Value> {
    match projection {
        Value::Object(map) => {
            if let Some(Value::Array(traces)) = map.get("traces") {
                return traces.last().cloned();
            }
            if map.get("trace_id").is_some() {
                return Some(projection.clone());
            }
            None
        }
        Value::Array(traces) => traces.last().cloned(),
        _ => None,
    }
}

fn find_trace_by_request_id(projection: &Value, request_id: &str) -> Option<Value> {
    if request_id.eq_ignore_ascii_case("latest") {
        return latest_trace_from_projection(projection);
    }

    match projection {
        Value::Object(map) => {
            if map.get("trace_id").and_then(Value::as_str) == Some(request_id) {
                return Some(projection.clone());
            }
            if let Some(Value::Array(traces)) = map.get("traces") {
                return traces
                    .iter()
                    .find(|trace| trace.get("trace_id").and_then(Value::as_str) == Some(request_id))
                    .cloned();
            }
            None
        }
        Value::Array(traces) => traces
            .iter()
            .find(|trace| trace.get("trace_id").and_then(Value::as_str) == Some(request_id))
            .cloned(),
        _ => None,
    }
}

async fn get_inspector_circuits(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let schematic = schematic_snapshot(&state);
    let transition_count = schematic
        .nodes
        .iter()
        .filter(|node| matches!(&node.kind, NodeKind::Atom))
        .count();
    let has_capability_rules = schematic.nodes.iter().any(|node| {
        node.bus_capability
            .as_ref()
            .map(|policy| !policy.allow.is_empty() || !policy.deny.is_empty())
            .unwrap_or(false)
    });

    Ok(inspector_envelope(
        "inspector.circuits.v1",
        serde_json::json!({
            "count": 1,
            "items": [
                {
                    "id": schematic.id,
                    "name": schematic.name,
                    "schema_version": schematic.schema_version,
                    "node_count": schematic.nodes.len(),
                    "edge_count": schematic.edges.len(),
                    "transition_count": transition_count,
                    "has_bus_capability_rules": has_capability_rules
                }
            ]
        }),
    ))
}

async fn get_inspector_circuit_by_name(
    headers: HeaderMap,
    AxPath(name): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let schematic = schematic_snapshot(&state);
    if name != schematic.name && name != schematic.id {
        return Err(policy_error(StatusCode::NOT_FOUND, "circuit_not_found"));
    }

    let public_projection_loaded = state
        .public_projection
        .lock()
        .ok()
        .map(|slot| slot.is_some())
        .unwrap_or(false);
    let internal_projection_loaded = state
        .internal_projection
        .lock()
        .ok()
        .map(|slot| slot.is_some())
        .unwrap_or(false);

    Ok(inspector_envelope(
        "inspector.circuit.v1",
        serde_json::json!({
            "circuit": {
                "id": schematic.id,
                "name": schematic.name,
                "schema_version": schematic.schema_version,
                "node_count": schematic.nodes.len(),
                "edge_count": schematic.edges.len(),
            },
            "runtime_state": {
                "public_projection_loaded": public_projection_loaded,
                "internal_projection_loaded": internal_projection_loaded,
                "public_projection_path": state.public_projection_path,
                "internal_projection_path": state.internal_projection_path,
            },
            "schematic": schematic
        }),
    ))
}

async fn get_inspector_bus(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let schematic = schematic_snapshot(&state);

    let mut resource_types = HashSet::new();
    let mut transition_capabilities = Vec::new();

    for node in &schematic.nodes {
        if !node.resource_type.trim().is_empty() && node.resource_type != "()" {
            resource_types.insert(node.resource_type.clone());
        }
        if !matches!(&node.kind, NodeKind::Atom) {
            continue;
        }

        let mut allow = node
            .bus_capability
            .as_ref()
            .map(|policy| policy.allow.clone())
            .unwrap_or_default();
        let mut deny = node
            .bus_capability
            .as_ref()
            .map(|policy| policy.deny.clone())
            .unwrap_or_default();
        allow.sort();
        deny.sort();
        let access = if allow.is_empty() && deny.is_empty() {
            "unrestricted"
        } else {
            "restricted"
        };

        transition_capabilities.push(serde_json::json!({
            "transition": node.label,
            "resource_type": node.resource_type,
            "access": access,
            "allow": allow,
            "deny": deny
        }));
    }

    let mut resources = resource_types.into_iter().collect::<Vec<_>>();
    resources.sort();

    Ok(inspector_envelope(
        "inspector.bus.v1",
        serde_json::json!({
            "resource_types": resources,
            "transition_capabilities": transition_capabilities
        }),
    ))
}

async fn get_inspector_timeline_by_request_id(
    headers: HeaderMap,
    AxPath(request_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    let projection = load_internal_projection_value(&state);
    let trace = find_trace_by_request_id(&projection, &request_id)
        .ok_or_else(|| policy_error(StatusCode::NOT_FOUND, "timeline_request_not_found"))?;

    Ok(inspector_envelope(
        "inspector.timeline.v1",
        serde_json::json!({
            "request_id": request_id,
            "trace": trace
        }),
    ))
}

struct SocketLifecycle {
    token: Option<CancellationToken>,
    active: tokio::sync::watch::Sender<usize>,
}

impl SocketLifecycle {
    fn new(token: Option<CancellationToken>) -> Self {
        let (active, _) = tokio::sync::watch::channel(0);
        Self { token, active }
    }

    fn acquire(self: &Arc<Self>) -> SocketLease {
        self.active.send_modify(|active| *active += 1);
        SocketLease(self.clone())
    }

    async fn cancelled(&self) {
        match &self.token {
            Some(token) => {
                token.cancelled().await;
            }
            None => std::future::pending::<()>().await,
        }
    }

    async fn join(&self) {
        let mut active = self.active.subscribe();
        while *active.borrow_and_update() != 0 {
            if active.changed().await.is_err() {
                break;
            }
        }
    }
}

struct SocketLease(Arc<SocketLifecycle>);

impl Drop for SocketLease {
    fn drop(&mut self) {
        self.0.active.send_modify(|active| *active -= 1);
    }
}

async fn ws_handler(
    headers: HeaderMap,
    ws: WebSocketUpgrade,
    State(state): State<InspectorState>,
) -> impl IntoResponse {
    if let Err(err) = ensure_internal_access(&headers, &state.auth_policy) {
        return err.into_response();
    }
    reserve_socket_upgrade(ws, state.sockets)
}

fn reserve_socket_upgrade<F>(ws: WebSocketUpgrade<F>, lifecycle: Arc<SocketLifecycle>) -> Response
where
    F: axum::extract::ws::OnFailedUpgrade,
{
    // Reserve ownership before the upgrade response, covering late upgrade and
    // failed-upgrade races while the managed server is draining.
    let lease = lifecycle.acquire();
    ws.on_upgrade(move |socket| async move {
        let _lease = lease;
        handle_socket(socket, lifecycle).await;
    })
}

async fn get_quick_view_html() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        QUICK_VIEW_HTML,
    )
}

async fn get_quick_view_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        QUICK_VIEW_JS,
    )
}

async fn get_quick_view_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        QUICK_VIEW_CSS,
    )
}

async fn handle_socket(socket: WebSocket, lifecycle: Arc<SocketLifecycle>) {
    let (sender, incoming) = socket.split();
    handle_socket_io(sender, incoming, lifecycle, get_sender().subscribe()).await;
}

async fn handle_socket_io<S, I, E>(
    mut sender: S,
    mut incoming: I,
    lifecycle: Arc<SocketLifecycle>,
    mut rx: broadcast::Receiver<String>,
) where
    S: futures::Sink<Message> + Unpin,
    I: futures::Stream<Item = Result<Message, E>> + Unpin,
{
    loop {
        let received = tokio::select! {
            biased;
            _ = lifecycle.cancelled() => {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), sender.send(Message::Close(Some(axum::extract::ws::CloseFrame {
                    code: 1001,
                    reason: "Inspector shutting down".into(),
                })))).await;
                break;
            }
            // Observe peer closure even when no broadcast arrives. Receiving also
            // lets the WebSocket protocol handle control frames promptly.
            message = incoming.next() => {
                match message {
                    None | Some(Err(_)) => break,
                    Some(Ok(Message::Close(_))) => {
                        // Flush the protocol's queued close reply before dropping
                        // the transport, so the peer observes a normal close.
                        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), sender.close()).await;
                        break;
                    }
                    Some(Ok(_)) => continue,
                }
            }
            message = receive_broadcast(&mut rx) => message,
        };
        match received {
            Ok(message) => {
                let sent = tokio::select! {
                    biased;
                    _ = lifecycle.cancelled() => continue,
                    sent = tokio::time::timeout(std::time::Duration::from_secs(5), sender.send(Message::Text(message))) => sent,
                };
                if !matches!(sent, Ok(Ok(()))) {
                    break;
                }
            }
            Err(BroadcastReceiveEnd::Lagged(skipped)) => {
                tracing::warn!(
                    skipped,
                    "Inspector event subscriber lagged; closing only this connection"
                );
                break;
            }
            Err(BroadcastReceiveEnd::Closed) => break,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum BroadcastReceiveEnd {
    Lagged(u64),
    Closed,
}

async fn receive_broadcast(
    receiver: &mut broadcast::Receiver<String>,
) -> Result<String, BroadcastReceiveEnd> {
    receiver.recv().await.map_err(|error| match error {
        broadcast::error::RecvError::Lagged(skipped) => BroadcastReceiveEnd::Lagged(skipped),
        broadcast::error::RecvError::Closed => BroadcastReceiveEnd::Closed,
    })
}

fn env_flag_with_validity(name: &str, default: bool) -> (bool, bool) {
    match std::env::var(name) {
        Ok(value) => match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "yes" => (true, true),
            "0" | "false" | "off" | "no" => (false, true),
            _ => (default, false),
        },
        Err(std::env::VarError::NotPresent) => (default, true),
        Err(std::env::VarError::NotUnicode(_)) => (default, false),
    }
}

fn parse_role(headers: &HeaderMap) -> Result<AccessRole, &'static str> {
    let raw = headers
        .get("x-ranvier-role")
        .ok_or("missing_x_ranvier_role")?
        .to_str()
        .map_err(|_| "invalid_x_ranvier_role")?
        .trim()
        .to_ascii_lowercase();

    match raw.as_str() {
        "viewer" => Ok(AccessRole::Viewer),
        "operator" => Ok(AccessRole::Operator),
        "admin" => Ok(AccessRole::Admin),
        _ => Err("invalid_x_ranvier_role"),
    }
}

fn has_tenant(headers: &HeaderMap) -> bool {
    headers
        .get("x-ranvier-tenant")
        .and_then(|v| v.to_str().ok())
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

fn policy_error(code: StatusCode, message: &'static str) -> (StatusCode, Json<Value>) {
    (
        code,
        Json(serde_json::json!({
            "error": message
        })),
    )
}

fn ensure_public_access(
    headers: &HeaderMap,
    policy: &AuthPolicy,
) -> Result<(), (StatusCode, Json<Value>)> {
    if !policy.enforce_headers {
        return Ok(());
    }
    parse_role(headers)
        .map(|_| ())
        .map_err(|e| policy_error(StatusCode::UNAUTHORIZED, e))
}

fn ensure_internal_access(
    headers: &HeaderMap,
    policy: &AuthPolicy,
) -> Result<(), (StatusCode, Json<Value>)> {
    if !policy.enforce_headers {
        return Ok(());
    }

    let role = parse_role(headers).map_err(|e| policy_error(StatusCode::UNAUTHORIZED, e))?;
    if role == AccessRole::Viewer {
        return Err(policy_error(
            StatusCode::FORBIDDEN,
            "role_forbidden_for_internal_endpoint",
        ));
    }
    if policy.require_tenant_for_internal && !has_tenant(headers) {
        return Err(policy_error(
            StatusCode::FORBIDDEN,
            "missing_x_ranvier_tenant",
        ));
    }
    Ok(())
}

// --- M201: New API endpoints ---

async fn api_get_routes(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;

    let registered = routes::list_routes();

    // Also enrich from schematic node schemas
    let schematic = schematic_snapshot(&state);
    let mut route_list: Vec<Value> = registered
        .iter()
        .map(|r| {
            // Find matching node in schematic by label
            let node_schemas = schematic.nodes.iter().find(|n| {
                Some(r.circuit_name.as_deref().unwrap_or(""))
                    == Some(n.label.as_str())
            });

            serde_json::json!({
                "method": r.method,
                "path": r.path,
                "circuit_name": r.circuit_name,
                "input_schema": r.input_schema.clone().or_else(|| node_schemas.and_then(|n| n.input_schema.clone())),
                "output_schema": r.output_schema.clone().or_else(|| node_schemas.and_then(|n| n.output_schema.clone())),
            })
        })
        .collect();

    // If no routes registered, build from schematic nodes
    if route_list.is_empty() {
        route_list = schematic
            .nodes
            .iter()
            .filter(|n| n.input_schema.is_some() || n.output_schema.is_some())
            .map(|n| {
                serde_json::json!({
                    "circuit_name": n.label,
                    "input_type": n.input_type,
                    "output_type": n.output_type,
                    "input_schema": n.input_schema,
                    "output_schema": n.output_schema,
                })
            })
            .collect();
    }

    Ok(inspector_envelope(
        "inspector.routes.v1",
        serde_json::json!({
            "count": route_list.len(),
            "routes": route_list
        }),
    ))
}

async fn api_post_routes_schema(
    headers: HeaderMap,
    State(state): State<InspectorState>,
    Json(body): Json<routes::SchemaLookupRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;

    // Look up from route registry first
    if let Some(route) = routes::find_route(&body.method, &body.path) {
        if let Some(schema) = route.input_schema {
            return Ok(inspector_envelope(
                "inspector.route_schema.v1",
                serde_json::json!({
                    "method": body.method,
                    "path": body.path,
                    "schema": schema
                }),
            ));
        }
    }

    // Fallback: look in schematic nodes
    let schematic = schematic_snapshot(&state);
    for node in &schematic.nodes {
        if let Some(schema) = &node.input_schema {
            return Ok(inspector_envelope(
                "inspector.route_schema.v1",
                serde_json::json!({
                    "method": body.method,
                    "path": body.path,
                    "schema": schema
                }),
            ));
        }
    }

    Err(policy_error(StatusCode::NOT_FOUND, "schema_not_found"))
}

async fn api_post_routes_sample(
    headers: HeaderMap,
    State(state): State<InspectorState>,
    Json(body): Json<routes::SampleRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;

    // Find the schema for this route
    let schema_val = {
        if let Some(route) = routes::find_route(&body.method, &body.path) {
            route.input_schema
        } else {
            // Fallback: look in schematic nodes
            let schematic = schematic_snapshot(&state);
            schematic.nodes.iter().find_map(|n| n.input_schema.clone())
        }
    };

    let Some(schema_val) = schema_val else {
        return Err(policy_error(StatusCode::NOT_FOUND, "schema_not_found"));
    };

    let sample = match body.mode.as_str() {
        "random" => schema::generate_sample(&schema_val),
        _ => schema::generate_template(&schema_val),
    };

    Ok(inspector_envelope(
        "inspector.route_sample.v1",
        serde_json::json!({
            "method": body.method,
            "path": body.path,
            "mode": body.mode,
            "sample": sample
        }),
    ))
}

async fn api_post_relay(
    headers: HeaderMap,
    State(state): State<InspectorState>,
    body: Result<Json<relay::RelayRequest>, JsonRejection>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;

    // Defense in depth: the relay route is also omitted from Production.
    if state.profile != RuntimeProfile::Development {
        return Err(policy_error(
            StatusCode::FORBIDDEN,
            "relay_only_in_dev_mode",
        ));
    }

    let Json(body) = body.map_err(|rejection| {
        let (status, code, message) = match rejection.status() {
            StatusCode::PAYLOAD_TOO_LARGE => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "Relay request exceeds body budget",
            ),
            StatusCode::UNSUPPORTED_MEDIA_TYPE => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                "Relay request requires application/json",
            ),
            _ => (
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Relay request must match the JSON request contract",
            ),
        };
        (
            status,
            Json(serde_json::json!({ "error": code, "message": message })),
        )
    })?;

    let Some(relay_state) = &state.relay_state else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "error": "relay_not_configured",
                "message": "No relay target configured. Use Inspector::with_relay_target() to enable."
            })),
        ));
    };

    match relay::execute_relay(relay_state, body).await {
        Ok(response) => Ok(inspector_envelope(
            "inspector.relay.v2",
            serde_json::to_value(&response).unwrap_or(Value::Null),
        )),
        Err(err) => Err((
            err.status_code(),
            Json(serde_json::to_value(&err).unwrap_or(Value::Null)),
        )),
    }
}

async fn api_get_stored_traces(
    headers: HeaderMap,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    let Some(store) = &state.trace_store else {
        return Ok(inspector_envelope(
            "inspector.traces_stored.v1",
            serde_json::json!({
                "total": 0,
                "traces": [],
                "note": "No trace store configured"
            }),
        ));
    };

    let query = trace_store::TraceQuery::default();
    match store.query(query).await {
        Ok(traces) => Ok(inspector_envelope(
            "inspector.traces_stored.v1",
            serde_json::json!({
                "total": traces.len(),
                "traces": traces
            }),
        )),
        Err(e) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "trace_store_error", "message": e })),
        )),
    }
}

async fn api_get_lineage(
    headers: HeaderMap,
    AxPath(trace_id): AxPath<String>,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    let Some(store) = &state.trace_store else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no_trace_store" })),
        ));
    };

    let trace = store.get(&trace_id).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "trace_store_error", "message": e })),
        )
    })?;

    let Some(trace) = trace else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "trace_not_found", "trace_id": trace_id })),
        ));
    };

    match lineage::extract_lineage(&trace) {
        Some(lin) => Ok(inspector_envelope(
            "inspector.lineage.v1",
            serde_json::to_value(&lin).unwrap_or_default(),
        )),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "error": "no_lineage_data",
                "trace_id": trace_id,
                "note": "Trace has no timeline_json"
            })),
        )),
    }
}

#[derive(Deserialize)]
struct TraceDiffQuery {
    a: String,
    b: String,
}

async fn api_get_trace_diff(
    headers: HeaderMap,
    Query(params): Query<TraceDiffQuery>,
    State(state): State<InspectorState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    ensure_internal_access(&headers, &state.auth_policy)?;
    state.bearer_auth.validate(&headers)?;

    let Some(store) = &state.trace_store else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no_trace_store" })),
        ));
    };

    let trace_a = store.get(&params.a).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "trace_store_error", "message": e })),
        )
    })?;
    let trace_b = store.get(&params.b).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "trace_store_error", "message": e })),
        )
    })?;

    let Some(trace_a) = trace_a else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "trace_not_found", "trace_id": params.a })),
        ));
    };
    let Some(trace_b) = trace_b else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "trace_not_found", "trace_id": params.b })),
        ));
    };

    let lin_a = lineage::extract_lineage(&trace_a).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no_lineage_data", "trace_id": params.a })),
        )
    })?;
    let lin_b = lineage::extract_lineage(&trace_b).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "no_lineage_data", "trace_id": params.b })),
        )
    })?;

    let diff = lineage::diff_traces(&lin_a, &lin_b);
    Ok(inspector_envelope(
        "inspector.trace_diff.v1",
        serde_json::to_value(&diff).unwrap_or_default(),
    ))
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn blocked_socket_flush_is_cancelled_and_ownership_drains() {
        verify_blocked_socket_cancellation(false).await;
    }

    #[tokio::test]
    async fn blocked_socket_readiness_is_cancelled_and_ownership_drains() {
        verify_blocked_socket_cancellation(true).await;
    }

    async fn verify_blocked_socket_cancellation(block_ready: bool) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct BlockedSink {
            waiting: Arc<tokio::sync::Notify>,
            accepted: Arc<AtomicUsize>,
            closes: Arc<AtomicUsize>,
            block_ready: bool,
            dropped: Arc<AtomicUsize>,
        }
        impl futures::Sink<Message> for BlockedSink {
            type Error = std::convert::Infallible;
            fn poll_ready(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                if self.block_ready {
                    self.waiting.notify_one();
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(Ok(()))
                }
            }
            fn start_send(
                self: std::pin::Pin<&mut Self>,
                message: Message,
            ) -> Result<(), Self::Error> {
                if let Message::Close(Some(frame)) = message {
                    assert_eq!(frame.code, 1001);
                    assert_eq!(frame.reason, "Inspector shutting down");
                    self.closes.fetch_add(1, Ordering::SeqCst);
                }
                self.accepted.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                self.waiting.notify_one();
                std::task::Poll::Pending
            }
            fn poll_close(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Result<(), Self::Error>> {
                std::task::Poll::Pending
            }
        }
        impl Drop for BlockedSink {
            fn drop(&mut self) {
                self.dropped.fetch_add(1, Ordering::SeqCst);
            }
        }
        let cancellation = CancellationToken::new();
        let lifecycle = Arc::new(SocketLifecycle::new(Some(cancellation.child_token())));
        let waiting = Arc::new(tokio::sync::Notify::new());
        let accepted = Arc::new(AtomicUsize::new(0));
        let closes = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicUsize::new(0));
        let sink = BlockedSink {
            waiting: waiting.clone(),
            accepted: accepted.clone(),
            closes: closes.clone(),
            block_ready,
            dropped: dropped.clone(),
        };
        let (events, receiver) = broadcast::channel(4);
        let lease = lifecycle.acquire();
        let owner = lifecycle.clone();
        let mut socket = tokio::spawn(async move {
            let _lease = lease;
            handle_socket_io(
                sink,
                futures::stream::pending::<Result<Message, ()>>(),
                owner,
                receiver,
            )
            .await;
        });
        events.send("blocked-fixture".into()).unwrap();
        let blocked = tokio::time::timeout(Duration::from_secs(2), waiting.notified()).await;
        let count_before = *lifecycle.active.borrow();
        cancellation.cancel(CancellationReason::OperatorShutdown);
        let joined = tokio::time::timeout(Duration::from_secs(2), &mut socket).await;
        if joined.is_err() {
            socket.abort();
            let _ = socket.await;
        }
        blocked.expect("must reach blocked sink before cancellation");
        joined
            .expect("cancellation must bypass five-second send deadline")
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), lifecycle.join())
            .await
            .unwrap();
        assert_eq!(count_before, 1);
        assert_eq!(
            accepted.load(Ordering::SeqCst),
            if block_ready { 0 } else { 2 },
            "text and bounded close attempt"
        );
        assert_eq!(closes.load(Ordering::SeqCst), usize::from(!block_ready));
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        assert_eq!(*lifecycle.active.borrow(), 0);
    }

    #[tokio::test]
    async fn late_actual_upgrade_after_cancellation_closes_and_releases_ownership() {
        use tokio::io::AsyncReadExt;
        let cancellation = CancellationToken::new();
        let lifecycle = Arc::new(SocketLifecycle::new(Some(cancellation.child_token())));
        let reserved = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let app = Router::new().route(
            "/events",
            get({
                let lifecycle = lifecycle.clone();
                let reserved = reserved.clone();
                let release = release.clone();
                move |ws: WebSocketUpgrade| {
                    let lifecycle = lifecycle.clone();
                    let reserved = reserved.clone();
                    let release = release.clone();
                    async move {
                        let response = reserve_socket_upgrade(ws, lifecycle);
                        reserved.notify_one();
                        // Hold the actual 101 until cancellation and drain have begun.
                        release.notified().await;
                        response
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stop = CancellationToken::new();
        let server_stop = stop.clone();
        let mut server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    server_stop.cancelled().await;
                })
                .await
        });
        let mut client = tokio::spawn(async move {
            let response = reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap()
                .get(format!("http://{address}/events"))
                .header(header::CONNECTION, "upgrade")
                .header(header::UPGRADE, "websocket")
                .header("Sec-WebSocket-Version", "13")
                .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::SWITCHING_PROTOCOLS);
            let mut stream = response.upgrade().await.unwrap();
            let mut prefix = [0u8; 4];
            stream.read_exact(&mut prefix).await.unwrap();
            let mut reason = [0u8; 23];
            stream.read_exact(&mut reason).await.unwrap();
            let mut extra = [0u8; 1];
            let eof = stream.read(&mut extra).await.unwrap();
            (prefix, reason, eof)
        });
        let reservation = tokio::time::timeout(Duration::from_secs(2), reserved.notified()).await;
        let count_before = *lifecycle.active.borrow();
        cancellation.cancel(CancellationReason::OperatorShutdown);
        let owner = lifecycle.clone();
        let mut drained = tokio::spawn(async move { owner.join().await });
        tokio::task::yield_now().await;
        let waiting = !drained.is_finished();
        release.notify_one();
        let receipt = tokio::time::timeout(Duration::from_secs(2), &mut client).await;
        if receipt.is_err() {
            client.abort();
            let _ = client.await;
        }
        let drain = tokio::time::timeout(Duration::from_secs(2), &mut drained).await;
        if drain.is_err() {
            drained.abort();
            let _ = drained.await;
        }
        stop.cancel(CancellationReason::OperatorShutdown);
        let joined = tokio::time::timeout(Duration::from_secs(2), &mut server).await;
        if joined.is_err() {
            server.abort();
            let _ = server.await;
        }
        reservation.expect("reservation before cancellation");
        assert_eq!(count_before, 1);
        assert!(waiting, "drain must wait for held upgrade");
        let (prefix, reason, eof) = receipt.unwrap().unwrap();
        assert_eq!(prefix[0], 0x88, "unmasked final Close frame");
        assert_eq!(prefix[1], 25, "unmasked bounded close payload");
        assert_eq!(&prefix[2..], &1001u16.to_be_bytes());
        assert_eq!(&reason, b"Inspector shutting down");
        assert_eq!(eof, 0, "late upgraded transport must terminate");
        drain.unwrap().unwrap();
        joined.unwrap().unwrap().unwrap();
        assert_eq!(*lifecycle.active.borrow(), 0);
    }

    #[tokio::test]
    async fn failed_actual_upgrade_releases_reserved_socket_ownership() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cancellation = CancellationToken::new();
        let lifecycle = Arc::new(SocketLifecycle::new(Some(cancellation.child_token())));
        let failures = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(tokio::sync::Notify::new());
        let reserved = Arc::new(AtomicUsize::new(0));
        struct RefuseResponse(hyper_util::rt::TokioIo<tokio::net::TcpStream>);
        impl hyper::rt::Read for RefuseResponse {
            fn poll_read(
                self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
                buf: hyper::rt::ReadBufCursor<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                hyper::rt::Read::poll_read(std::pin::Pin::new(&mut self.get_mut().0), cx, buf)
            }
        }
        impl hyper::rt::Write for RefuseResponse {
            fn poll_write(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
                _: &[u8],
            ) -> std::task::Poll<std::io::Result<usize>> {
                std::task::Poll::Ready(Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "fixture response write refused",
                )))
            }
            fn poll_flush(
                self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                hyper::rt::Write::poll_flush(std::pin::Pin::new(&mut self.get_mut().0), cx)
            }
            fn poll_shutdown(
                self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                hyper::rt::Write::poll_shutdown(std::pin::Pin::new(&mut self.get_mut().0), cx)
            }
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let mut server = tokio::spawn({
            let lifecycle = lifecycle.clone();
            let failures = failures.clone();
            let failed = failed.clone();
            let reserved = reserved.clone();
            async move {
                let (stream, _) = listener.accept().await.unwrap();
                let service = hyper::service::service_fn(
                    move |request: hyper::Request<hyper::body::Incoming>| {
                        let lifecycle = lifecycle.clone();
                        let failures = failures.clone();
                        let failed = failed.clone();
                        let reserved = reserved.clone();
                        async move {
                            let (mut parts, _) = request.into_parts();
                            let ws = WebSocketUpgrade::from_request_parts(&mut parts, &())
                                .await
                                .unwrap();
                            let response = reserve_socket_upgrade(
                                ws.on_failed_upgrade(move |_| {
                                    failures.fetch_add(1, Ordering::SeqCst);
                                    failed.notify_one();
                                }),
                                lifecycle.clone(),
                            );
                            reserved.store(*lifecycle.active.borrow(), Ordering::SeqCst);
                            Ok::<_, std::convert::Infallible>(response)
                        }
                    },
                );
                hyper::server::conn::http1::Builder::new()
                    .serve_connection(
                        RefuseResponse(hyper_util::rt::TokioIo::new(stream)),
                        service,
                    )
                    .with_upgrades()
                    .await
            }
        });
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap()
            .get(format!("http://{address}/events"))
            .header(header::CONNECTION, "upgrade")
            .header(header::UPGRADE, "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")
            .send()
            .await;
        let failure = tokio::time::timeout(Duration::from_secs(2), failed.notified()).await;
        let drained = tokio::time::timeout(Duration::from_secs(2), lifecycle.join()).await;
        cancellation.cancel(CancellationReason::OperatorShutdown);
        let joined = tokio::time::timeout(Duration::from_secs(2), &mut server).await;
        if joined.is_err() {
            server.abort();
            let _ = server.await;
        }
        assert!(
            response.is_err(),
            "response writer must fail before upgrade"
        );
        failure.expect("actual failed-upgrade callback required");
        drained.expect("failed upgrade must release its reserved lease");
        assert!(joined.unwrap().unwrap().is_err());
        assert_eq!(reserved.load(Ordering::SeqCst), 1);
        assert_eq!(failures.load(Ordering::SeqCst), 1);
        assert_eq!(*lifecycle.active.borrow(), 0);
    }
    #[tokio::test]
    async fn socket_lifecycle_join_waits_for_every_reserved_lease() {
        let lifecycle = std::sync::Arc::new(super::SocketLifecycle::new(None));
        let first = lifecycle.acquire();
        let second = lifecycle.acquire();
        let owner = lifecycle.clone();
        let joined = tokio::spawn(async move { owner.join().await });
        tokio::task::yield_now().await;
        assert!(!joined.is_finished());
        drop(first);
        tokio::task::yield_now().await;
        assert!(!joined.is_finished());
        drop(second);
        tokio::time::timeout(std::time::Duration::from_secs(1), joined)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*lifecycle.active.borrow(), 0);
    }

    #[tokio::test]
    async fn socket_lifecycle_observes_existing_and_future_parent_cancellation() {
        let token = ranvier_core::cancellation::CancellationToken::new();
        let lifecycle = super::SocketLifecycle::new(Some(token.child_token()));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(5), lifecycle.cancelled())
                .await
                .is_err()
        );
        token.cancel(ranvier_core::cancellation::CancellationReason::OperatorShutdown);
        tokio::time::timeout(std::time::Duration::from_secs(1), lifecycle.cancelled())
            .await
            .unwrap();
        let late = super::SocketLifecycle::new(Some(token.child_token()));
        tokio::time::timeout(std::time::Duration::from_secs(1), late.cancelled())
            .await
            .unwrap();
    }
    use super::*;
    use async_trait::async_trait;
    use ranvier_core::schematic::Schematic;
    use std::time::Duration;

    // Optional cross-language contract capture; normal tests do not write files.
    fn capture_relay_response(name: &str, status: reqwest::StatusCode, media: &str, body: &Value) {
        let Some(directory) = std::env::var_os("RANVIER_RELAY_CONTRACT_CAPTURE_DIR") else {
            return;
        };
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        let capture = serde_json::json!({
            "status": status.as_u16(), "content_type": media, "body": body,
        });
        std::fs::write(
            directory.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&capture).unwrap(),
        )
        .unwrap();
    }

    #[derive(Default)]
    struct TestStateInspector {
        resume_calls: Arc<Mutex<Vec<(String, String)>>>,
    }

    #[async_trait]
    impl StateInspector for TestStateInspector {
        async fn get_state(&self, trace_id: &str) -> Result<StateSnapshot, StateQueryError> {
            match trace_id {
                "missing" => Err(StateQueryError::NotFound),
                "store-down" => Err(StateQueryError::StoreUnavailable {
                    reason: "fixture-secret-dsn".to_owned(),
                }),
                "corrupt" => Err(StateQueryError::Invalid {
                    reason: "fixture-secret-detail".to_owned(),
                }),
                _ => Ok(StateSnapshot::new(
                    3,
                    StateReconciliation::PendingIntent {
                        event_sequence: 2,
                        step: 1,
                        node_id: Some("charge".to_owned()),
                    },
                    serde_json::json!({
                        "trace_id": trace_id,
                        "private_payload": "test-state"
                    }),
                )),
            }
        }

        async fn force_resume(
            &self,
            trace_id: &str,
            target_node: &str,
            _payload_override: Option<Value>,
            expected_revision: Option<u64>,
        ) -> Result<u64, InterventionError> {
            match (trace_id, expected_revision) {
                ("missing", _) => return Err(InterventionError::NotFound),
                ("store-down", _) => {
                    return Err(InterventionError::StoreUnavailable {
                        reason: "fixture-secret-dsn".to_owned(),
                    });
                }
                (_, Some(expected)) if expected != 3 => {
                    return Err(InterventionError::StaleRevision {
                        expected,
                        actual: 3,
                    });
                }
                _ => {}
            }
            self.resume_calls
                .lock()
                .expect("resume call lock")
                .push((trace_id.to_owned(), target_node.to_owned()));
            Ok(3)
        }
    }

    async fn send_state_route_request(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        token: Option<&str>,
        role: Option<&str>,
        tenant: Option<&str>,
    ) -> reqwest::Response {
        let mut request = client.request(method.clone(), url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(role) = role {
            request = request.header("X-Ranvier-Role", role);
        }
        if let Some(tenant) = tenant {
            request = request.header("X-Ranvier-Tenant", tenant);
        }
        if method == reqwest::Method::POST {
            request = request.json(&serde_json::json!({
                "target_node": "after",
                "force": true,
                "payload_override": null
            }));
        }
        request.send().await.expect("internal state route request")
    }

    fn reserve_listener() -> (u16, tokio::net::TcpListener) {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        std_listener.set_nonblocking(true).expect("set nonblocking");
        let port = std_listener.local_addr().expect("local addr").port();
        let listener =
            tokio::net::TcpListener::from_std(std_listener).expect("tokio listener conversion");
        (port, listener)
    }

    async fn wait_ready(port: u16) {
        let client = reqwest::Client::new();
        for _ in 0..30 {
            if client
                .get(format!("http://127.0.0.1:{port}/schematic"))
                .send()
                .await
                .map(|_| true)
                .unwrap_or(false)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("inspector server did not become ready");
    }

    fn resolved(profile: RuntimeProfile, document: &str) -> ResolvedRuntimeConfig {
        let path = std::env::temp_dir().join(format!(
            "ranvier-inspector-policy-{}.toml",
            uuid::Uuid::new_v4()
        ));
        std::fs::write(&path, document).unwrap();
        let resolved = ResolvedRuntimeConfig::from_file_for(&path, profile).unwrap();
        std::fs::remove_file(path).unwrap();
        resolved
    }

    #[tokio::test]
    async fn managed_cancellation_stops_server_and_metrics_owner() {
        let (port, listener) = reserve_listener();
        let token = CancellationToken::new();
        let inspector =
            Inspector::new(Schematic::new("managed-cancellation"), port).with_mode("dev");
        let server_token = token.clone();
        let handle = tokio::spawn(async move {
            inspector
                .serve_with_listener_and_cancellation(listener, server_token)
                .await
        });

        wait_ready(port).await;
        assert!(token.cancel(CancellationReason::OperatorShutdown));
        let result = tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("managed Inspector should stop")
            .expect("managed Inspector task should join");
        assert!(result.is_ok());
    }

    #[test]
    fn production_policy_aggregates_profile_bind_auth_and_cors_violations() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let inspector = Inspector::new(Schematic::new("unsafe-production"), 9090)
            .with_mode("dev")
            .allow_unauthenticated();
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();
        let codes = error.report().violation_codes().collect::<Vec<_>>();

        assert!(codes.contains(&StartupPolicyCode::LegacyModeConflict));
        assert!(codes.contains(&StartupPolicyCode::InspectorAuthMissing));
        assert!(codes.contains(&StartupPolicyCode::InspectorBindImplicit));
        assert!(codes.contains(&StartupPolicyCode::InspectorCorsPermissive));
    }

    #[test]
    fn typed_production_policy_passes_with_explicit_safe_configuration() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let inspector = Inspector::new(Schematic::new("safe-production"), 9090)
            .with_runtime_profile(RuntimeProfile::Production)
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Admin,
                "sentinel-secret-token",
            );

        assert!(runtime.validate_startup(&[&inspector]).is_ok());
    }

    #[test]
    fn legacy_mode_invalid_and_conflict_are_not_silently_development() {
        let development = resolved(RuntimeProfile::Development, "");
        let invalid = Inspector::new(Schematic::new("invalid-mode"), 9090).with_mode("staging");
        let invalid_error = development.validate_startup(&[&invalid]).unwrap_err();
        assert_eq!(
            invalid_error.report().violation_codes().collect::<Vec<_>>(),
            vec![StartupPolicyCode::LegacyModeInvalid]
        );

        let production = resolved(RuntimeProfile::Production, "");
        let conflict = Inspector::new(Schematic::new("conflicting-mode"), 9090)
            .with_mode("dev")
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .with_bearer_token("token");
        let conflict_error = production.validate_startup(&[&conflict]).unwrap_err();
        assert!(
            conflict_error
                .report()
                .violation_codes()
                .any(|code| code == StartupPolicyCode::LegacyModeConflict)
        );
    }

    #[test]
    fn legacy_unauthenticated_flag_requires_typed_production_acknowledgement() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let inspector = Inspector::new(Schematic::new("legacy-ack"), 9090)
            .with_runtime_profile(RuntimeProfile::Production)
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .allow_unauthenticated();
        assert!(runtime.validate_startup(&[&inspector]).is_err());

        let acknowledged = resolved(
            RuntimeProfile::Production,
            r#"
[[runtime.unsafe_acknowledgements]]
policy_code = "INSPECTOR_AUTH_MISSING"
id = "INC-INSPECTOR-1"
owner = "release-owner"
rationale = "sentinel-private-rationale"
review_on = "2099-01-01"
expires_on = "2099-01-02"
"#,
        );
        let report = acknowledged.validate_startup(&[&inspector]).unwrap();
        assert_eq!(
            report.status(),
            ranvier_core::runtime_policy::StartupPolicyStatus::AcknowledgedUnsafe
        );
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(serialized.contains("INC-INSPECTOR-1"));
        assert!(!serialized.contains("sentinel-private-rationale"));
    }

    #[test]
    fn production_policy_rejects_unbounded_retention_and_disabled_redaction() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let mut inspector = Inspector::new(Schematic::new("unsafe-retention"), 9090)
            .with_runtime_profile(RuntimeProfile::Production)
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .with_principal_credential("tester", auth::CredentialRole::Admin, "token-0123456789ab")
            .with_trace_registry_config(TraceRegistryConfig {
                max_traces: 0,
                trace_ttl: Duration::ZERO,
            });
        inspector.redaction_policy.mode_override = Some(RedactionMode::Off);
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();
        let codes = error.report().violation_codes().collect::<Vec<_>>();

        assert_eq!(
            codes
                .iter()
                .filter(|code| **code == StartupPolicyCode::InspectorRetentionUnbounded)
                .count(),
            2
        );
        assert!(codes.contains(&StartupPolicyCode::ConfigValueInvalid));
    }

    #[test]
    fn malformed_payload_and_redaction_configuration_fail_in_development() {
        let runtime = resolved(RuntimeProfile::Development, "");
        let mut inspector = Inspector::new(Schematic::new("invalid-policy-env"), 9090)
            .with_runtime_profile(RuntimeProfile::Development);
        inspector.payload_policy_valid = false;
        inspector.redaction_policy.valid = false;
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();

        assert_eq!(error.unacknowledged_count(), 2);
        assert!(
            error
                .report()
                .violation_codes()
                .all(|code| code == StartupPolicyCode::ConfigValueInvalid)
        );
    }

    #[test]
    fn malformed_auth_boolean_configuration_fails_in_development() {
        let runtime = resolved(RuntimeProfile::Development, "");
        let mut inspector = Inspector::new(Schematic::new("invalid-auth-env"), 9090)
            .with_runtime_profile(RuntimeProfile::Development);
        inspector.auth_policy.enforce_headers_valid = false;
        inspector.auth_policy.require_tenant_for_internal_valid = false;
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();

        assert_eq!(error.unacknowledged_count(), 2);
        assert!(
            error
                .report()
                .violation_codes()
                .all(|code| code == StartupPolicyCode::ConfigValueInvalid)
        );
        let serialized = serde_json::to_string(error.report()).unwrap();
        assert!(serialized.contains("role_header_config_valid"));
        assert!(serialized.contains("tenant_config_valid"));
    }

    #[test]
    fn production_policy_report_and_debug_surfaces_do_not_leak_values() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let inspector = Inspector::new(Schematic::new("sentinel-schematic"), 9090)
            .with_runtime_profile(RuntimeProfile::Production)
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Admin,
                "sentinel-secret-token",
            )
            .with_public_projection(serde_json::json!({
                "payload": "sentinel-captured-payload"
            }));
        let report = runtime.validate_startup(&[&inspector]).unwrap();
        let serialized = serde_json::to_string(&report).unwrap();

        assert!(!serialized.contains("sentinel-secret-token"));
        assert!(!serialized.contains("sentinel-captured-payload"));
        assert!(serialized.contains("event_ttl_ms"));
        assert!(serialized.contains("public_redaction"));
    }

    #[test]
    fn validated_development_defaults_to_loopback() {
        let runtime = resolved(RuntimeProfile::Development, "");
        let validated = Inspector::new(Schematic::new("loopback-development"), 0)
            .with_runtime_profile(RuntimeProfile::Development)
            .validate(&runtime)
            .unwrap();

        assert_eq!(
            validated.inspector.validated_bind_address(),
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
    }

    #[test]
    fn redaction_defaults_public_and_internal_surfaces() {
        let policy = TelemetryRedactionPolicy::default();
        let src = serde_json::json!({
            "email": "user@example.com",
            "summary": { "ok": true }
        });

        let public = apply_projection_redaction(src.clone(), ProjectionSurface::Public, &policy);
        let internal = apply_projection_redaction(src, ProjectionSurface::Internal, &policy);

        assert_eq!(public["email"], "[REDACTED]");
        assert_eq!(public["summary"]["ok"].as_bool(), Some(true));
        assert_eq!(internal["email"], "user@example.com");
    }

    #[test]
    fn strict_mode_filters_attribute_bag_by_allowlist() {
        let policy = TelemetryRedactionPolicy {
            mode_override: Some(RedactionMode::Strict),
            allow_keys: {
                let mut keys = std::collections::HashSet::new();
                keys.insert("ranvier.circuit".to_string());
                keys
            },
            ..Default::default()
        };

        let src = serde_json::json!({
            "attributes": {
                "ranvier.circuit": "CheckoutCircuit",
                "customer_id": "u-123",
                "api_key": "secret-key"
            }
        });

        let out = apply_projection_redaction(src, ProjectionSurface::Internal, &policy);
        assert_eq!(out["attributes"]["ranvier.circuit"], "CheckoutCircuit");
        assert_eq!(out["attributes"]["api_key"], "[REDACTED]");
        assert!(out["attributes"].get("customer_id").is_none());
    }

    #[test]
    fn custom_sensitive_patterns_are_applied() {
        let mut policy = TelemetryRedactionPolicy::default();
        policy.sensitive_patterns.push("tenant_id".to_string());

        let src = serde_json::json!({
            "tenant_id": "team-a",
            "trace_id": "abc123"
        });

        let out = apply_projection_redaction(src, ProjectionSurface::Public, &policy);
        assert_eq!(out["tenant_id"], "[REDACTED]");
        assert_eq!(out["trace_id"], "abc123");
    }

    #[tokio::test]
    async fn dev_mode_exposes_quick_view_and_internal_routes() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("dev-test"), port).with_mode("dev");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let quick = client
            .get(format!("http://127.0.0.1:{port}/quick-view"))
            .send()
            .await
            .expect("quick-view request");
        let internal = client
            .get(format!("http://127.0.0.1:{port}/trace/internal"))
            .send()
            .await
            .expect("internal request");
        let events = client
            .get(format!("http://127.0.0.1:{port}/events"))
            .send()
            .await
            .expect("events request");
        let circuits = client
            .get(format!("http://127.0.0.1:{port}/inspector/circuits"))
            .send()
            .await
            .expect("circuits request");
        let bus = client
            .get(format!("http://127.0.0.1:{port}/inspector/bus"))
            .send()
            .await
            .expect("bus request");
        let timeline = client
            .get(format!(
                "http://127.0.0.1:{port}/inspector/timeline/bootstrap"
            ))
            .send()
            .await
            .expect("timeline request");

        assert_eq!(quick.status(), reqwest::StatusCode::OK);
        assert_eq!(internal.status(), reqwest::StatusCode::OK);
        assert_ne!(events.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(circuits.status(), reqwest::StatusCode::OK);
        assert_eq!(bus.status(), reqwest::StatusCode::OK);
        assert_eq!(timeline.status(), reqwest::StatusCode::OK);
        let circuits_json: Value =
            serde_json::from_str(&circuits.text().await.expect("circuits text"))
                .expect("circuits json");
        let bus_json: Value =
            serde_json::from_str(&bus.text().await.expect("bus text")).expect("bus json");
        let timeline_json: Value =
            serde_json::from_str(&timeline.text().await.expect("timeline text"))
                .expect("timeline json");
        assert_eq!(circuits_json["kind"], "inspector.circuits.v1");
        assert_eq!(bus_json["kind"], "inspector.bus.v1");
        assert_eq!(timeline_json["kind"], "inspector.timeline.v1");

        handle.abort();
    }

    #[tokio::test]
    async fn prod_mode_hides_quick_view_and_internal_routes() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-test"), port)
            .with_mode("prod")
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Admin,
                "prod-principal-token",
            );
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let quick = client
            .get(format!("http://127.0.0.1:{port}/quick-view"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("quick-view request");
        let internal = client
            .get(format!("http://127.0.0.1:{port}/trace/internal"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("internal request");
        let events = client
            .get(format!("http://127.0.0.1:{port}/events"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("events request");
        let circuits = client
            .get(format!("http://127.0.0.1:{port}/inspector/circuits"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("circuits request");
        let debug = client
            .get(format!("http://127.0.0.1:{port}/debug/pause/bootstrap"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("debug request");
        let state = client
            .get(format!("http://127.0.0.1:{port}/api/v1/state/bootstrap"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("state request");
        let public = client
            .get(format!("http://127.0.0.1:{port}/trace/public"))
            .header("Authorization", "Bearer prod-principal-token")
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("public request");

        assert_eq!(quick.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(internal.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(events.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(circuits.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(debug.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(state.status(), reqwest::StatusCode::NOT_FOUND);
        assert_eq!(public.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    #[tokio::test]
    async fn prod_mode_rejects_missing_bearer_token_at_startup() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-missing-auth"), port).with_mode("prod");

        let err = inspector
            .serve_with_listener(listener)
            .await
            .expect_err("prod mode without bearer token should fail before serving");

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("prod mode requires"));
    }

    #[test]
    fn prod_mode_allows_explicit_unauthenticated_acknowledgement() {
        let inspector = Inspector::new(Schematic::new("prod-ack"), 0)
            .with_mode("prod")
            .allow_unauthenticated();

        assert!(inspector.validate_legacy_startup_policy().is_ok());
    }

    #[test]
    fn empty_bearer_token_is_treated_as_disabled() {
        let inspector = Inspector::new(Schematic::new("prod-empty-token"), 0)
            .with_mode("prod")
            .with_bearer_token("   ");

        assert!(inspector.validate_legacy_startup_policy().is_err());
    }

    #[tokio::test]
    async fn authenticated_relay_route_preserves_upstream_status_and_body_failures() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for case in ["success", "invalid-json", "invalid-status", "timeout"] {
            let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let upstream_address = upstream.local_addr().unwrap();
            let backend = tokio::spawn(async move {
                let (mut socket, _) =
                    tokio::time::timeout(std::time::Duration::from_secs(3), upstream.accept())
                        .await
                        .unwrap()
                        .unwrap();
                let mut request = [0; 4096];
                assert!(socket.read(&mut request).await.unwrap() > 0);
                if case == "timeout" {
                    socket
                        .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
                        .await
                        .unwrap();
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                } else {
                    let body = if case == "success" || case == "invalid-status" {
                        "{\"reason\":\"conflict\"}"
                    } else {
                        "invalid"
                    };
                    let upstream_status = if case == "invalid-status" {
                        "600 Invalid"
                    } else {
                        "409 Conflict"
                    };
                    let response = format!(
                        "HTTP/1.1 {upstream_status}\r\nContent-Length: {}\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
            });
            let (port, listener) = reserve_listener();
            let mut inspector = Inspector::new(Schematic::new("relay-upstream"), port)
                .with_mode("dev")
                .with_bearer_token("fixture-token");
            inspector.relay_state = Some(
                relay::RelayState::new(relay::RelayConfig {
                    target_url: format!("http://{upstream_address}"),
                    timeout_ms: if case == "timeout" { 100 } else { 2000 },
                    max_concurrent: 1,
                })
                .unwrap(),
            );
            let token = CancellationToken::new();
            let server_token = token.clone();
            let server = tokio::spawn(async move {
                inspector
                    .serve_with_listener_and_cancellation(listener, server_token)
                    .await
            });
            wait_ready(port).await;
            let response = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap()
                .post(format!("http://127.0.0.1:{port}/api/v1/relay"))
                .bearer_auth("fixture-token")
                .json(&serde_json::json!({"method":"GET", "path":"/"}))
                .send()
                .await
                .unwrap();
            let status = response.status();
            let media = response.headers()["content-type"]
                .to_str()
                .unwrap()
                .to_owned();
            let body = response.json::<Value>().await.unwrap();
            token.cancel(CancellationReason::OperatorShutdown);
            tokio::time::timeout(std::time::Duration::from_secs(3), server)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            backend.await.unwrap();
            capture_relay_response(case, status, &media, &body);
            match case {
                "success" => {
                    assert_eq!(status, reqwest::StatusCode::OK);
                    assert_eq!(body["kind"], "inspector.relay.v2");
                    assert_eq!(body["data"]["status"], 409);
                    assert_eq!(body["data"]["body"]["reason"], "conflict");
                    assert_eq!(
                        body["data"]["headers"]["set-cookie"],
                        serde_json::json!(["a=1", "b=2"])
                    );
                }
                "invalid-json" | "invalid-status" => {
                    assert_eq!(status, reqwest::StatusCode::BAD_GATEWAY);
                    assert_eq!(body["error"], "internal_error");
                }
                _ => {
                    assert_eq!(status, reqwest::StatusCode::GATEWAY_TIMEOUT);
                    assert_eq!(body["error"], "timeout");
                }
            }
        }
    }

    #[tokio::test]
    async fn relay_route_requires_bearer_and_preserves_input_and_busy_status() {
        let (port, listener) = reserve_listener();
        let relay = relay::RelayState::new(relay::RelayConfig {
            target_url: "http://127.0.0.1:1".into(),
            timeout_ms: 100,
            max_concurrent: 1,
        })
        .unwrap();
        let semaphore = relay.semaphore.clone();
        let mut inspector = Inspector::new(Schematic::new("relay-route"), port)
            .with_mode("dev")
            .with_bearer_token("fixture-relay-token");
        inspector.relay_state = Some(relay);
        let token = CancellationToken::new();
        let server_token = token.clone();
        let handle = tokio::spawn(async move {
            inspector
                .serve_with_listener_and_cancellation(listener, server_token)
                .await
        });
        wait_ready(port).await;
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap();
        let url = format!("http://127.0.0.1:{port}/api/v1/relay");
        let payload = serde_json::json!({"method":"invalid method SENTINEL", "path":"/"});
        let unauthorized = client.post(&url).json(&payload).send().await.unwrap();
        let unauthorized_status = unauthorized.status();
        let unauthorized_media = unauthorized.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        let unauthorized_body = unauthorized.json::<Value>().await.unwrap();
        let authorized = client
            .post(&url)
            .bearer_auth("fixture-relay-token")
            .json(&payload)
            .send()
            .await
            .unwrap();
        let authorized_status = authorized.status();
        let authorized_media = authorized.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        let authorized_body = authorized.text().await.unwrap();
        let malformed_unauthorized = client
            .post(&url)
            .header("content-type", "application/json")
            .body("{SECRET malformed")
            .send()
            .await
            .unwrap();
        let malformed_unauthorized_status = malformed_unauthorized.status();
        let malformed_unauthorized_media = malformed_unauthorized.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned();
        let malformed_unauthorized_body = malformed_unauthorized.json::<Value>().await.unwrap();
        let mut rejected_inputs = Vec::new();
        for (payload, content_type, expected_status, expected_code) in [
            (
                "{SECRET malformed".to_owned(),
                "application/json",
                reqwest::StatusCode::BAD_REQUEST,
                "invalid_request",
            ),
            (
                r#"{"method":12,"path":"/SECRET"}"#.to_owned(),
                "application/json",
                reqwest::StatusCode::BAD_REQUEST,
                "invalid_request",
            ),
            (
                "SECRET".to_owned(),
                "text/plain",
                reqwest::StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
            ),
            (
                "x".repeat(2 * 1024 * 1024 + 1),
                "application/json",
                reqwest::StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
            ),
        ] {
            let response = client
                .post(&url)
                .bearer_auth("fixture-relay-token")
                .header("content-type", content_type)
                .body(payload)
                .send()
                .await
                .unwrap();
            let status = response.status();
            let content_type = response.headers()["content-type"]
                .to_str()
                .unwrap()
                .to_owned();
            let body = response.text().await.unwrap();
            rejected_inputs.push((status, content_type, body, expected_status, expected_code));
        }
        let permit = semaphore.acquire().await.unwrap();
        let busy = client
            .post(&url)
            .bearer_auth("fixture-relay-token")
            .json(&serde_json::json!({"method":"GET", "path":"/"}))
            .send()
            .await
            .unwrap();
        let busy_status = busy.status();
        let busy_media = busy.headers()["content-type"].to_str().unwrap().to_owned();
        let busy_body = busy.json::<Value>().await.unwrap();
        drop(permit);
        token.cancel(CancellationReason::OperatorShutdown);
        tokio::time::timeout(std::time::Duration::from_secs(3), handle)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        capture_relay_response(
            "unauthorized",
            unauthorized_status,
            &unauthorized_media,
            &unauthorized_body,
        );
        capture_relay_response(
            "malformed-unauthorized",
            malformed_unauthorized_status,
            &malformed_unauthorized_media,
            &malformed_unauthorized_body,
        );
        capture_relay_response(
            "invalid-method",
            authorized_status,
            &authorized_media,
            &serde_json::from_str(&authorized_body).unwrap(),
        );
        capture_relay_response("busy", busy_status, &busy_media, &busy_body);
        assert_eq!(unauthorized_status, reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(
            malformed_unauthorized_status,
            reqwest::StatusCode::UNAUTHORIZED
        );
        for (index, (status, content_type, body, expected_status, expected_code)) in
            rejected_inputs.into_iter().enumerate()
        {
            assert_eq!(status, expected_status);
            assert_eq!(content_type, "application/json");
            assert!(!body.contains("SECRET"));
            let body: Value = serde_json::from_str(&body).unwrap();
            capture_relay_response(&format!("input-{index}"), status, &content_type, &body);
            assert_eq!(body["error"], expected_code);
            assert!(body["message"].is_string());
        }
        assert_eq!(authorized_status, reqwest::StatusCode::BAD_REQUEST);
        assert!(!authorized_body.contains("SENTINEL"));
        assert_eq!(busy_status, reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(busy_body["error"], "concurrency_limit");
        assert_eq!(semaphore.available_permits(), 1);
    }

    #[tokio::test]
    async fn relay_route_header_policy_rejections_match_access_contract() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("relay-access-contract"), port)
            .with_mode("dev")
            .with_bearer_token("fixture-token")
            .with_auth_enforcement(true)
            .with_require_tenant_for_internal(true);
        let token = CancellationToken::new();
        let server_token = token.clone();
        let server = tokio::spawn(async move {
            inspector
                .serve_with_listener_and_cancellation(listener, server_token)
                .await
        });
        wait_ready(port).await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let mut captures = Vec::new();
        for (name, role, expected_status, expected_code) in [
            (
                "access-viewer",
                Some("viewer"),
                reqwest::StatusCode::FORBIDDEN,
                "role_forbidden_for_internal_endpoint",
            ),
            (
                "access-missing-tenant",
                Some("operator"),
                reqwest::StatusCode::FORBIDDEN,
                "missing_x_ranvier_tenant",
            ),
            (
                "access-missing-role",
                None,
                reqwest::StatusCode::UNAUTHORIZED,
                "missing_x_ranvier_role",
            ),
        ] {
            let mut request = client
                .post(format!("http://127.0.0.1:{port}/api/v1/relay"))
                .bearer_auth("fixture-token")
                .json(&serde_json::json!({"method":"GET", "path":"/"}));
            if let Some(role) = role {
                request = request.header("x-ranvier-role", role);
            }
            let response = request.send().await.unwrap();
            let status = response.status();
            let media = response.headers()["content-type"]
                .to_str()
                .unwrap()
                .to_owned();
            let body = response.json::<Value>().await.unwrap();
            captures.push((name, status, media, body, expected_status, expected_code));
        }
        token.cancel(CancellationReason::OperatorShutdown);
        tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        for (name, status, media, body, expected_status, expected_code) in captures {
            assert_eq!(status, expected_status);
            assert_eq!(body, serde_json::json!({"error": expected_code}));
            capture_relay_response(name, status, &media, &body);
        }
    }

    #[tokio::test]
    async fn bearer_auth_protects_public_schematic_endpoint() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("bearer-public"), port)
            .with_mode("dev")
            .with_bearer_token("secret-token-123");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();

        let no_auth = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .send()
            .await
            .expect("schematic without auth");
        assert_eq!(no_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

        let correct_auth = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .header("Authorization", "Bearer secret-token-123")
            .send()
            .await
            .expect("schematic with correct token");
        assert_eq!(correct_auth.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    /// M428 TOKEN-ROTATION-01 (D-M428-4): tokens rotate by a coordinated
    /// restart with no overlap window. After the restart the old token must be
    /// rejected and only the new one accepted. Runs with the Production
    /// profile and a role header, as a deployed Inspector would.
    #[tokio::test]
    async fn restart_rotation_rejects_the_old_bearer_token() {
        async fn status(port: u16, token: &str) -> reqwest::StatusCode {
            reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}/schematic"))
                .header("Authorization", format!("Bearer {token}"))
                .header("X-Ranvier-Role", "viewer")
                .send()
                .await
                .expect("schematic request")
                .status()
        }

        let (old_port, listener) = reserve_listener();
        let before = Inspector::new(Schematic::new("rotation"), old_port)
            .with_mode("prod")
            .with_principal_credential("tester", auth::CredentialRole::Admin, "fixture-token-old");
        let old = tokio::spawn(async move {
            let _ = before.serve_with_listener(listener).await;
        });
        wait_ready(old_port).await;
        assert_eq!(
            status(old_port, "fixture-token-old").await,
            reqwest::StatusCode::OK
        );
        assert_eq!(
            status(old_port, "fixture-token-new").await,
            reqwest::StatusCode::UNAUTHORIZED,
            "the new token must not work before the restart (no overlap)"
        );

        old.abort();
        let _ = old.await;
        assert!(
            reqwest::Client::new()
                .get(format!("http://127.0.0.1:{old_port}/schematic"))
                .send()
                .await
                .is_err(),
            "the old process must be gone before the new one serves"
        );

        let (port, listener) = reserve_listener();
        let after = Inspector::new(Schematic::new("rotation"), port)
            .with_mode("prod")
            .with_principal_credential("tester", auth::CredentialRole::Admin, "fixture-token-new");
        let new = tokio::spawn(async move {
            let _ = after.serve_with_listener(listener).await;
        });
        wait_ready(port).await;
        assert_eq!(
            status(port, "fixture-token-old").await,
            reqwest::StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(port, "fixture-token-new").await,
            reqwest::StatusCode::OK
        );

        new.abort();
    }

    /// M428 TRACE-ID-ALIGNMENT-01: a Circuit span with `ranvier.trace_id`
    /// is listed under that id; without one (or with an empty one) the
    /// registry generates an id.
    #[test]
    fn trace_list_uses_the_application_trace_id() {
        use tracing_subscriber::prelude::*;
        let subscriber = tracing_subscriber::registry().with(layer());
        tracing::subscriber::with_default(subscriber, || {
            let span = tracing::info_span!(
                "Circuit",
                ranvier.circuit = "AlignedCircuit",
                ranvier.trace_id = "aligned-trace-1"
            );
            drop(span.enter());
            let span = tracing::info_span!(
                "Circuit",
                ranvier.circuit = "AlignedCircuit",
                ranvier.trace_id = ""
            );
            drop(span.enter());
        });
        let ids: Vec<String> = get_trace_registry()
            .lock()
            .expect("trace registry")
            .list_all()
            .into_iter()
            .filter(|record| record.circuit == "AlignedCircuit")
            .map(|record| record.trace_id)
            .collect();
        assert!(ids.contains(&"aligned-trace-1".to_string()), "{ids:?}");
        assert!(
            ids.iter().any(|id| id.starts_with("alignedcircuit-")),
            "an empty id falls back to a generated one: {ids:?}"
        );
    }

    #[tokio::test]
    async fn dev_mode_keeps_permissive_cors_for_local_tools() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("dev-cors"), port).with_mode("dev");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let response = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .header("Origin", "https://studio.local")
            .send()
            .await
            .expect("dev cors request");

        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.headers().get("access-control-allow-origin"),
            Some(&reqwest::header::HeaderValue::from_static("*"))
        );

        handle.abort();
    }

    #[tokio::test]
    async fn prod_mode_disables_permissive_cors_by_default() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-cors"), port)
            .with_mode("prod")
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Admin,
                "prod-principal-token",
            );
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let response = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .header("Origin", "https://studio.local")
            .header("Authorization", "Bearer prod-principal-token")
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("prod cors request");

        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );

        handle.abort();
    }

    #[tokio::test]
    async fn production_public_projection_redacts_payload_and_token_values() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-redaction"), port)
            .with_mode("prod")
            .with_principal_credential("tester", auth::CredentialRole::Admin, "sentinel-auth-token")
            .with_public_projection(serde_json::json!({
                "token": "sentinel-captured-payload",
                "summary": { "ok": true }
            }));
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let response = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/trace/public"))
            .header("Authorization", "Bearer sentinel-auth-token")
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("public projection request");
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body = response.text().await.expect("public projection body");
        assert!(!body.contains("sentinel-auth-token"));
        assert!(!body.contains("sentinel-captured-payload"));
        assert!(body.contains("[REDACTED]"));

        handle.abort();
    }

    /// D-M428-2: Production requires a valid role even when role enforcement
    /// was not configured, and explicitly turning it off has no effect there.
    #[tokio::test]
    async fn production_binds_the_role_to_the_principal_credential() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-role"), port)
            .with_mode("prod")
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Viewer,
                "prod-principal-token",
            )
            .with_bearer_token("shared-token-value")
            .with_auth_enforcement(false);
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let request = |role: Option<&'static str>| {
            let mut builder = client
                .get(format!("http://127.0.0.1:{port}/schematic"))
                .header("Authorization", "Bearer prod-principal-token");
            if let Some(role) = role {
                builder = builder.header("X-Ranvier-Role", role);
            }
            builder.send()
        };
        // Without the header the request acts as the credential's role.
        let missing = request(None).await.expect("schematic without role");
        let invalid = request(Some("root"))
            .await
            .expect("schematic with unknown role");
        let viewer = request(Some("viewer")).await.expect("schematic as viewer");
        let above = request(Some("operator"))
            .await
            .expect("schematic as operator");
        assert_eq!(missing.status(), reqwest::StatusCode::OK);
        assert_eq!(invalid.status(), reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(viewer.status(), reqwest::StatusCode::OK);
        assert_eq!(above.status(), reqwest::StatusCode::FORBIDDEN);

        // The shared token is refused in production (0.54).
        let shared = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .header("Authorization", "Bearer shared-token-value")
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("schematic with the shared token");
        assert_eq!(shared.status(), reqwest::StatusCode::UNAUTHORIZED);
        let body: Value = shared.json().await.expect("refusal json");
        assert_eq!(body["error"], "shared_token_refused");

        let health: Value = client
            .get(format!("http://127.0.0.1:{port}/healthz"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("healthz request")
            .json()
            .await
            .expect("healthz json");
        assert_eq!(
            health["data"]["auth"]["role_header_enforced"].as_bool(),
            Some(true)
        );

        handle.abort();
    }

    #[tokio::test]
    async fn healthz_reports_prod_policy() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("prod-health"), port)
            .with_mode("prod")
            .with_principal_credential(
                "tester",
                auth::CredentialRole::Admin,
                "prod-principal-token",
            );
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let response = client
            .get(format!("http://127.0.0.1:{port}/healthz"))
            .header("Authorization", "Bearer prod-principal-token")
            .send()
            .await
            .expect("healthz request");

        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: Value = response.json().await.expect("healthz json");
        assert_eq!(body["kind"], "inspector.health.v1");
        assert_eq!(body["data"]["mode"], "prod");
        assert_eq!(body["data"]["auth"]["bearer_enabled"].as_bool(), Some(true));
        assert_eq!(
            body["data"]["auth"]["allow_unauthenticated"].as_bool(),
            Some(false)
        );
        assert_eq!(body["data"]["cors"]["policy"], "no_permissive_headers");
        assert_eq!(body["data"]["routes"]["internal"].as_bool(), Some(false));
        assert_eq!(body["data"]["routes"]["events"].as_bool(), Some(false));
        assert_eq!(body["data"]["routes"]["quick_view"].as_bool(), Some(false));

        handle.abort();
    }

    #[tokio::test]
    async fn timeline_endpoint_returns_not_found_for_unknown_request() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("timeline-test"), port).with_mode("dev");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let timeline = client
            .get(format!(
                "http://127.0.0.1:{port}/inspector/timeline/unknown-request"
            ))
            .send()
            .await
            .expect("timeline request");
        assert_eq!(timeline.status(), reqwest::StatusCode::NOT_FOUND);

        handle.abort();
    }

    #[tokio::test]
    async fn auth_enforcement_rejects_missing_role_header() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("auth-public"), port)
            .with_mode("dev")
            .with_auth_enforcement(true);
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let schematic = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .send()
            .await
            .expect("schematic request");
        assert_eq!(schematic.status(), reqwest::StatusCode::UNAUTHORIZED);

        handle.abort();
    }

    /// M435 U6 (O2): open-trace list and diagnosis endpoints.
    struct DiagnosisFixture;
    #[async_trait::async_trait]
    impl StateInspector for DiagnosisFixture {
        async fn get_state(&self, _: &str) -> Result<StateSnapshot, StateQueryError> {
            Err(StateQueryError::NotFound)
        }
        async fn force_resume(
            &self,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: Option<u64>,
        ) -> Result<u64, InterventionError> {
            Err(InterventionError::NotFound)
        }
        async fn list_open(&self, request: &OpenTraceRequest) -> Result<Value, StateQueryError> {
            match request.cursor.as_deref() {
                Some("unsupported") => Err(StateQueryError::ListUnsupported),
                Some("down") => Err(StateQueryError::StoreUnavailable {
                    reason: "fixture-secret-dsn".into(),
                }),
                _ => Ok(serde_json::json!({
                    "traces": [{"trace_id": "ord-3", "reason": "pending_intent",
                                "limit_seen": request.limit, "age_seen": request.older_than_ms}],
                    "next_cursor": null
                })),
            }
        }
        async fn diagnose(
            &self,
            trace_id: &str,
            request: &DiagnoseRequest,
        ) -> Result<Value, StateQueryError> {
            if trace_id == "missing" {
                return Err(StateQueryError::NotFound);
            }
            Ok(serde_json::json!({
                "kind": "ranvier.diagnosis.v1",
                "trace_id": trace_id,
                "rerun_safe_seen": request.rerun_safe,
                "fault": {"Unknown": "HTTP 504", "api_key": "fixture-secret-key"}
            }))
        }
    }

    #[tokio::test]
    async fn open_and_diagnosis_endpoints_follow_the_contract() {
        async fn get(port: u16, path: &str, role: &str) -> (reqwest::StatusCode, String) {
            let response = reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}{path}"))
                .header("X-Ranvier-Role", role)
                .send()
                .await
                .expect("request");
            (response.status(), response.text().await.expect("body"))
        }
        for include_fault in [false, true] {
            let (port, listener) = reserve_listener();
            let inspector = Inspector::new(Schematic::new("fulfillment"), port)
                .with_mode("dev")
                .with_auth_enforcement(true)
                .with_state_inspector(Arc::new(DiagnosisFixture))
                .with_diagnosis_fault_payload(include_fault)
                .with_rerun_safe_steps(["ChargePayment"]);
            let handle = tokio::spawn(async move {
                let _ = inspector.serve_with_listener(listener).await;
            });
            wait_ready(port).await;

            // Viewers cannot read either endpoint.
            for path in ["/api/v1/open", "/api/v1/diagnosis/ord-3"] {
                let (status, _) = get(port, path, "viewer").await;
                assert_eq!(status, reqwest::StatusCode::FORBIDDEN, "{path}");
            }

            let (status, body) =
                get(port, "/api/v1/open?limit=2&older_than_ms=1000", "operator").await;
            assert_eq!(status, reqwest::StatusCode::OK);
            let body: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["kind"], "inspector.open.v1");
            assert_eq!(body["circuit"], "fulfillment");
            assert_eq!(body["traces"][0]["limit_seen"], 2);
            assert_eq!(body["traces"][0]["age_seen"], 1000);
            assert!(body["next_cursor"].is_null());

            for (cursor, status, code) in [
                (
                    "unsupported",
                    reqwest::StatusCode::NOT_IMPLEMENTED,
                    "open_list_unsupported",
                ),
                (
                    "down",
                    reqwest::StatusCode::SERVICE_UNAVAILABLE,
                    "state_store_unavailable",
                ),
            ] {
                let (got, body) =
                    get(port, &format!("/api/v1/open?cursor={cursor}"), "operator").await;
                assert_eq!(got, status);
                assert!(!body.contains("fixture-secret"), "{body}");
                let body: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(body["kind"], "inspector.open.error.v1");
                assert_eq!(body["error"], code);
            }

            let (status, body) = get(port, "/api/v1/diagnosis/ord-3", "operator").await;
            assert_eq!(status, reqwest::StatusCode::OK);
            assert!(
                !body.contains("fixture-secret-key"),
                "secret leaked: {body}"
            );
            let body: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["kind"], "ranvier.diagnosis.v1");
            assert_eq!(
                body["rerun_safe_seen"],
                serde_json::json!(["ChargePayment"])
            );
            if include_fault {
                assert_eq!(body["fault"]["Unknown"], "HTTP 504");
            } else {
                assert!(body["fault"].is_null());
            }

            let (status, body) = get(port, "/api/v1/diagnosis/missing", "operator").await;
            assert_eq!(status, reqwest::StatusCode::NOT_FOUND);
            let body: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(body["kind"], "inspector.diagnosis.error.v1");
            assert_eq!(body["error"], "trace_not_found");
            handle.abort();
        }
    }

    #[tokio::test]
    async fn auth_enforcement_blocks_viewer_internal_and_requires_tenant() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("auth-internal"), port)
            .with_mode("dev")
            .with_auth_enforcement(true)
            .with_require_tenant_for_internal(true);
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();

        let viewer_internal = client
            .get(format!("http://127.0.0.1:{port}/trace/internal"))
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("viewer internal request");
        assert_eq!(viewer_internal.status(), reqwest::StatusCode::FORBIDDEN);

        let operator_no_tenant = client
            .get(format!("http://127.0.0.1:{port}/trace/internal"))
            .header("X-Ranvier-Role", "operator")
            .send()
            .await
            .expect("operator internal request");
        assert_eq!(operator_no_tenant.status(), reqwest::StatusCode::FORBIDDEN);

        let operator_with_tenant = client
            .get(format!("http://127.0.0.1:{port}/trace/internal"))
            .header("X-Ranvier-Role", "operator")
            .header("X-Ranvier-Tenant", "team-a")
            .send()
            .await
            .expect("operator internal with tenant request");
        assert_eq!(operator_with_tenant.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    /// M428 `STATE-QUERY-RESULT-CONTRACT-01`: `inspector.state.v1` carries the
    /// revision, the reconciliation class and the live debugger state, and each
    /// failure has its own status and code without the internal reason.
    #[tokio::test]
    async fn state_query_returns_typed_results_without_leaking_reasons() {
        async fn query(port: u16, trace_id: &str) -> (reqwest::StatusCode, Value) {
            let response = reqwest::Client::new()
                .get(format!("http://127.0.0.1:{port}/api/v1/state/{trace_id}"))
                .send()
                .await
                .expect("state request");
            let status = response.status();
            let body = response.text().await.expect("state body");
            assert!(!body.contains("fixture-secret"), "reason leaked: {body}");
            (status, serde_json::from_str(&body).expect("state json"))
        }

        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("state-contract"), port)
            .with_mode("dev")
            .with_state_inspector(Arc::new(TestStateInspector::default()));
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let (status, body) = query(port, "state-contract-trace").await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(
            body,
            serde_json::json!({
                "kind": "inspector.state.v1",
                "trace_id": "state-contract-trace",
                "revision": 3,
                "reconciliation": {
                    "state": "pending_intent",
                    "event_sequence": 2,
                    "step": 1,
                    "node_id": "charge"
                },
                "live": "not_registered",
                "trace": {
                    "trace_id": "state-contract-trace",
                    "private_payload": "test-state"
                }
            })
        );

        let control = DebugControl::new();
        register_debug_control("state-contract-live".to_owned(), control.clone());
        let (_, body) = query(port, "state-contract-live").await;
        assert_eq!(body["live"], "running");
        control.pause();
        let (_, body) = query(port, "state-contract-live").await;
        assert_eq!(
            body["live"], "pause_requested",
            "an accepted pause not yet taken"
        );
        unregister_debug_control("state-contract-live");

        for (trace_id, status, code) in [
            ("missing", reqwest::StatusCode::NOT_FOUND, "trace_not_found"),
            (
                "store-down",
                reqwest::StatusCode::SERVICE_UNAVAILABLE,
                "state_store_unavailable",
            ),
            (
                "corrupt",
                reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                "state_invalid",
            ),
        ] {
            let (actual, body) = query(port, trace_id).await;
            assert_eq!(actual, status, "{trace_id}");
            assert_eq!(
                body,
                serde_json::json!({
                    "kind": "inspector.state.error.v1",
                    "error": code,
                    "trace_id": trace_id,
                    "live": "not_registered"
                })
            );
        }
        handle.abort();

        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("state-unconfigured"), port).with_mode("dev");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;
        let (status, body) = query(port, "any").await;
        assert_eq!(status, reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"], "state_query_not_configured");
        handle.abort();
    }

    /// M428 review: an intervention is bound to the revision the caller read,
    /// so a caller whose reply was lost can check it with a state query; a
    /// stale revision is a 409 with both revisions and nothing is recorded.
    #[tokio::test]
    async fn intervention_binds_the_callers_revision_and_reports_typed_errors() {
        let (port, listener) = reserve_listener();
        let state_inspector = Arc::new(TestStateInspector::default());
        let inspector = Inspector::new(Schematic::new("intervention-contract"), port)
            .with_mode("dev")
            .with_state_inspector(state_inspector.clone());
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        async fn resume(
            port: u16,
            trace_id: &str,
            expected: Value,
        ) -> (reqwest::StatusCode, Value) {
            let response = reqwest::Client::new()
                .post(format!(
                    "http://127.0.0.1:{port}/api/v1/state/{trace_id}/resume"
                ))
                .json(&serde_json::json!({
                    "target_node": "after",
                    "force": true,
                    "payload_override": null,
                    "expected_revision": expected
                }))
                .send()
                .await
                .expect("resume request");
            let status = response.status();
            let body = response.text().await.expect("resume body");
            assert!(!body.contains("fixture-secret"), "reason leaked: {body}");
            (status, serde_json::from_str(&body).expect("resume json"))
        }

        let (status, body) = resume(port, "t-1", serde_json::json!(3)).await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(
            body,
            serde_json::json!({
                "kind": "inspector.intervention.v1",
                "trace_id": "t-1",
                "target_node": "after",
                "expected_event_sequence": 3
            })
        );

        let (status, body) = resume(port, "t-1", serde_json::json!(2)).await;
        assert_eq!(status, reqwest::StatusCode::CONFLICT);
        assert_eq!(
            body,
            serde_json::json!({
                "kind": "inspector.intervention.error.v1",
                "error": "stale_revision",
                "trace_id": "t-1",
                "expected_revision": 2,
                "revision": 3
            })
        );
        assert_eq!(
            state_inspector.resume_calls.lock().expect("calls").len(),
            1,
            "the stale request recorded nothing"
        );

        for (trace_id, status, code) in [
            ("missing", reqwest::StatusCode::NOT_FOUND, "trace_not_found"),
            (
                "store-down",
                reqwest::StatusCode::SERVICE_UNAVAILABLE,
                "state_store_unavailable",
            ),
        ] {
            let (actual, body) = resume(port, trace_id, Value::Null).await;
            assert_eq!(actual, status, "{trace_id}");
            assert_eq!(body["error"], code);
        }
        handle.abort();
    }

    #[tokio::test]
    async fn state_and_debug_routes_enforce_internal_access_policy() {
        let (port, listener) = reserve_listener();
        let state_inspector = Arc::new(TestStateInspector::default());
        let inspector = Inspector::new(Schematic::new("state-auth"), port)
            .with_mode("dev")
            .with_bearer_token("state-test-token")
            .with_auth_enforcement(true)
            .with_require_tenant_for_internal(true)
            .with_state_inspector(state_inspector.clone());
        let cancellation = CancellationToken::new();
        let server_token = cancellation.clone();
        let handle = tokio::spawn(async move {
            inspector
                .serve_with_listener_and_cancellation(listener, server_token)
                .await
        });
        wait_ready(port).await;

        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()
            .expect("bounded state route client");
        let routes = [
            (
                reqwest::Method::GET,
                "/api/v1/state/trace-1",
                reqwest::StatusCode::OK,
            ),
            (
                reqwest::Method::POST,
                "/api/v1/state/trace-1/resume",
                reqwest::StatusCode::OK,
            ),
            (
                reqwest::Method::POST,
                "/debug/resume/auth-test-resume",
                reqwest::StatusCode::OK,
            ),
            (
                reqwest::Method::POST,
                "/debug/step/auth-test-step",
                reqwest::StatusCode::OK,
            ),
            (
                reqwest::Method::POST,
                "/debug/pause/auth-test-pause",
                reqwest::StatusCode::OK,
            ),
        ];
        let resume_control = DebugControl::new();
        resume_control.pause();
        let step_control = DebugControl::new();
        let pause_control = DebugControl::new();
        register_debug_control("auth-test-resume".to_owned(), resume_control.clone());
        register_debug_control("auth-test-step".to_owned(), step_control.clone());
        register_debug_control("auth-test-pause".to_owned(), pause_control.clone());

        let denied_cases = [
            (
                "missing bearer",
                None,
                Some("operator"),
                Some("team-a"),
                reqwest::StatusCode::UNAUTHORIZED,
            ),
            (
                "missing role",
                Some("state-test-token"),
                None,
                Some("team-a"),
                reqwest::StatusCode::UNAUTHORIZED,
            ),
            (
                "viewer role",
                Some("state-test-token"),
                Some("viewer"),
                Some("team-a"),
                reqwest::StatusCode::FORBIDDEN,
            ),
            (
                "missing tenant",
                Some("state-test-token"),
                Some("operator"),
                None,
                reqwest::StatusCode::FORBIDDEN,
            ),
        ];

        for (method, path, allowed_status) in routes {
            let url = format!("http://127.0.0.1:{port}{path}");
            if path.starts_with("/debug/") {
                for retired_method in [reqwest::Method::GET, reqwest::Method::HEAD] {
                    let response = send_state_route_request(
                        &client,
                        retired_method,
                        &url,
                        Some("state-test-token"),
                        Some("operator"),
                        Some("team-a"),
                    )
                    .await;
                    assert_eq!(response.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);
                    assert_eq!(response.headers()[reqwest::header::ALLOW], "POST");
                    match path {
                        "/debug/resume/auth-test-resume" => {
                            assert!(resume_control.should_pause("auth-test-node"));
                            resume_control.pause();
                        }
                        "/debug/step/auth-test-step" => {
                            assert!(!step_control.should_pause("auth-test-node"))
                        }
                        "/debug/pause/auth-test-pause" => {
                            assert!(!pause_control.should_pause("auth-test-node"))
                        }
                        _ => unreachable!(),
                    }
                }
            }
            for (case, token, role, tenant, expected_status) in denied_cases {
                let response =
                    send_state_route_request(&client, method.clone(), &url, token, role, tenant)
                        .await;
                assert_eq!(
                    response.status(),
                    expected_status,
                    "{case} should be rejected for {path}"
                );
                match path {
                    "/debug/resume/auth-test-resume" => {
                        assert!(
                            resume_control.should_pause("auth-test-node"),
                            "denied resume must leave the pending pause unchanged"
                        );
                        resume_control.pause();
                    }
                    "/debug/step/auth-test-step" => assert!(
                        !step_control.should_pause("auth-test-node"),
                        "denied step must not request a pause"
                    ),
                    "/debug/pause/auth-test-pause" => assert!(
                        !pause_control.should_pause("auth-test-node"),
                        "denied pause must not request a pause"
                    ),
                    _ => {}
                }
            }

            let allowed = send_state_route_request(
                &client,
                method,
                &url,
                Some("state-test-token"),
                Some("operator"),
                Some("team-a"),
            )
            .await;
            assert_eq!(allowed.status(), allowed_status, "authorized {path}");
            if path == "/api/v1/state/trace-1" {
                let body: Value = allowed.json().await.expect("state response JSON");
                assert_eq!(body["kind"], "inspector.state.v1");
                assert_eq!(body["trace_id"], "trace-1");
                assert_eq!(body["trace"]["private_payload"], "test-state");
            }
            match path {
                "/debug/resume/auth-test-resume" => assert!(
                    !resume_control.should_pause("auth-test-node"),
                    "authorized resume clears the pending pause"
                ),
                "/debug/step/auth-test-step" => assert!(
                    step_control.should_pause("auth-test-node"),
                    "authorized step requests a pause at the next node"
                ),
                "/debug/pause/auth-test-pause" => assert!(
                    pause_control.should_pause("auth-test-node"),
                    "authorized pause requests a pause at the next node"
                ),
                _ => {}
            }
        }

        let malformed_without_role = client
            .post(format!(
                "http://127.0.0.1:{port}/api/v1/state/trace-1/resume"
            ))
            .bearer_auth("state-test-token")
            .header("X-Ranvier-Tenant", "team-a")
            .header("Content-Type", "application/json")
            .body("{")
            .send()
            .await
            .expect("malformed resume without role");
        assert_eq!(
            malformed_without_role.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "role policy runs before malformed body details are returned"
        );

        let malformed_with_role = client
            .post(format!(
                "http://127.0.0.1:{port}/api/v1/state/trace-1/resume"
            ))
            .bearer_auth("state-test-token")
            .header("X-Ranvier-Role", "operator")
            .header("X-Ranvier-Tenant", "team-a")
            .header("Content-Type", "application/json")
            .body("{")
            .send()
            .await
            .expect("malformed resume with role");
        assert_eq!(
            malformed_with_role.status(),
            reqwest::StatusCode::BAD_REQUEST,
            "authorized malformed body retains the JSON rejection response"
        );

        assert_eq!(
            *state_inspector
                .resume_calls
                .lock()
                .expect("resume call lock"),
            vec![("trace-1".to_owned(), "after".to_owned())],
            "only the authorized resume request may mutate state"
        );

        unregister_debug_control("auth-test-resume");
        unregister_debug_control("auth-test-step");
        unregister_debug_control("auth-test-pause");

        for command in ["resume", "step", "pause"] {
            let response = send_state_route_request(
                &client,
                reqwest::Method::POST,
                &format!("http://127.0.0.1:{port}/debug/{command}/auth-test-missing"),
                Some("state-test-token"),
                Some("operator"),
                Some("team-a"),
            )
            .await;
            assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
            assert!(
                response
                    .bytes()
                    .await
                    .expect("missing trace body")
                    .is_empty()
            );
        }
        assert!(cancellation.cancel(CancellationReason::OperatorShutdown));
        tokio::time::timeout(std::time::Duration::from_secs(3), handle)
            .await
            .expect("state route server shutdown deadline")
            .expect("state route server task")
            .expect("state route server result");
    }

    #[tokio::test]
    async fn allow_unauthenticated_suppresses_auth_warning() {
        let (port, listener) = reserve_listener();
        // This should start without auth issues and without warnings in debug mode
        let inspector = Inspector::new(Schematic::new("unauth-test"), port)
            .with_mode("dev")
            .allow_unauthenticated();
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let schematic = client
            .get(format!("http://127.0.0.1:{port}/schematic"))
            .send()
            .await
            .expect("schematic request");
        assert_eq!(schematic.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    #[tokio::test]
    async fn bearer_auth_protects_metrics_endpoint() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("bearer-test"), port)
            .with_mode("dev")
            .with_bearer_token("secret-token-123");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();

        // Without token → 401
        let no_auth = client
            .get(format!("http://127.0.0.1:{port}/metrics"))
            .send()
            .await
            .expect("metrics without auth");
        assert_eq!(no_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // With wrong token → 401
        let wrong_auth = client
            .get(format!("http://127.0.0.1:{port}/metrics"))
            .header("Authorization", "Bearer wrong-token")
            .send()
            .await
            .expect("metrics with wrong token");
        assert_eq!(wrong_auth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // With correct token → 200
        let correct_auth = client
            .get(format!("http://127.0.0.1:{port}/metrics"))
            .header("Authorization", "Bearer secret-token-123")
            .send()
            .await
            .expect("metrics with correct token");
        assert_eq!(correct_auth.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    #[tokio::test]
    async fn lagging_event_subscriber_isolated_from_healthy_subscriber() {
        let (sender, _receiver) = broadcast::channel(2);
        let mut lagging = sender.subscribe();
        let mut healthy = sender.subscribe();

        for message in ["one", "two", "three"] {
            sender.send(message.to_string()).unwrap();
            assert_eq!(receive_broadcast(&mut healthy).await.unwrap(), message);
        }

        assert_eq!(
            receive_broadcast(&mut lagging).await.unwrap_err(),
            BroadcastReceiveEnd::Lagged(1)
        );

        sender.send("four".to_string()).unwrap();
        assert_eq!(receive_broadcast(&mut healthy).await.unwrap(), "four");
    }

    async fn serve_echo(auth: auth::BearerAuth) -> (u16, tokio::task::JoinHandle<()>) {
        async fn echo(headers: HeaderMap) -> Json<Value> {
            let get = |name: &str| {
                headers
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            Json(serde_json::json!({
                "role": get("x-ranvier-role"),
                "principal": get(PRINCIPAL_HEADER),
            }))
        }
        let (port, listener) = reserve_listener();
        let app = Router::new()
            .route("/echo", get(echo))
            .layer(middleware::from_fn_with_state(auth, require_bearer_auth));
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (port, handle)
    }

    async fn echo_call(
        port: u16,
        token: &str,
        role: Option<&str>,
        principal: Option<&str>,
    ) -> (reqwest::StatusCode, Value) {
        let mut request = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{port}/echo"))
            .bearer_auth(token);
        if let Some(role) = role {
            request = request.header("x-ranvier-role", role);
        }
        if let Some(principal) = principal {
            request = request.header(PRINCIPAL_HEADER, principal);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        (status, response.json::<Value>().await.unwrap())
    }

    #[tokio::test]
    async fn principal_credential_binds_role_and_principal() {
        let inspector = Inspector::new(Schematic::new("principals"), 0)
            .with_bearer_token("shared-token-value")
            .with_principal_credential(
                "alice",
                auth::CredentialRole::Operator,
                "alice-token-0123456789",
            )
            .with_principal_credential(
                "bob",
                auth::CredentialRole::Viewer,
                "bob-token-0123456789ab",
            );
        let (port, server) = serve_echo(inspector.bearer_auth.clone()).await;

        // No role header: acts as the credential's role, principal set.
        let (status, body) = echo_call(port, "alice-token-0123456789", None, None).await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(body["role"], "operator");
        assert_eq!(body["principal"], "alice");

        // A lower claim is allowed; a spoofed principal header is replaced.
        let (status, body) = echo_call(
            port,
            "alice-token-0123456789",
            Some("viewer"),
            Some("mallory"),
        )
        .await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(body["role"], "viewer");
        assert_eq!(body["principal"], "alice");

        // A claim above the credential is refused.
        let (status, body) = echo_call(port, "alice-token-0123456789", Some("admin"), None).await;
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "role_exceeds_credential");
        let (status, body) =
            echo_call(port, "bob-token-0123456789ab", Some("operator"), None).await;
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "role_exceeds_credential");

        // Shared token still works during the transition, with no principal,
        // and a client-sent principal header is stripped.
        let (status, body) =
            echo_call(port, "shared-token-value", Some("admin"), Some("mallory")).await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(body["role"], "admin");
        assert_eq!(body["principal"], Value::Null);

        // Unknown token.
        let (status, body) = echo_call(port, "nobody-token-0123456789", None, None).await;
        assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "invalid_bearer_token");
        server.abort();
    }

    #[test]
    fn principal_credentials_are_validated() {
        let ok =
            |p: &str, t: &str| auth::PrincipalCredential::new(p, auth::CredentialRole::Admin, t);
        assert!(auth::validate_principals(&[ok("a", "0123456789abcdef")]).is_ok());
        assert!(auth::validate_principals(&[ok("a", "short")]).is_err());
        assert!(auth::validate_principals(&[ok(" ", "0123456789abcdef")]).is_err());
        assert!(
            auth::validate_principals(&[ok("a", "0123456789abcdef"), ok("a", "0123456789abcdeg")])
                .is_err()
        );
        assert!(
            auth::validate_principals(&[ok("a", "0123456789abcdef"), ok("b", "0123456789abcdef")])
                .is_err()
        );
        let debug = format!("{:?}", ok("a", "0123456789abcdef"));
        assert!(!debug.contains("0123456789abcdef"));
    }

    #[test]
    #[should_panic(expected = "invalid Inspector principal credential")]
    fn principal_credential_builder_rejects_short_tokens() {
        let _ = Inspector::new(Schematic::new("principals"), 0).with_principal_credential(
            "alice",
            auth::CredentialRole::Operator,
            "short",
        );
    }
    /// O3: actions, approval and principals.
    #[derive(Default)]
    struct ActionFixture {
        calls: std::sync::Mutex<Vec<(String, bool, Option<String>, Option<String>)>>,
    }
    #[async_trait::async_trait]
    impl StateInspector for ActionFixture {
        async fn get_state(&self, _: &str) -> Result<StateSnapshot, StateQueryError> {
            Err(StateQueryError::NotFound)
        }
        async fn force_resume(
            &self,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: Option<u64>,
        ) -> Result<u64, InterventionError> {
            Err(InterventionError::NotFound)
        }
        async fn act(&self, trace_id: &str, request: &ActionRequest) -> Result<Value, ActionError> {
            let name = request.action["action"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if request.expected_revision != 4 {
                return Err(ActionError::StaleRevision {
                    expected: request.expected_revision,
                    actual: 4,
                });
            }
            self.calls.lock().unwrap().push((
                name.clone(),
                request.dry_run,
                request.operator.clone(),
                request.approver.clone(),
            ));
            Ok(serde_json::json!({
                "kind": "inspector.action.v1",
                "trace_id": trace_id,
                "action": name,
                "needs_approval": name != "complete",
                "applied": !request.dry_run,
                "requested_by": request.operator,
                "approved_by": request.approver,
            }))
        }
    }

    #[tokio::test]
    async fn actions_need_principals_and_a_second_person_for_approval() {
        const ALICE: &str = "alice-token-0123456789";
        const BOB: &str = "bob-token-0123456789ab";
        const BOT: &str = "bot-token-0123456789ab";
        let (port, listener) = reserve_listener();
        let fixture = Arc::new(ActionFixture::default());
        let inspector = Inspector::new(Schematic::new("orders"), port)
            .with_mode("dev")
            .with_bearer_token("shared-token-value")
            .with_principal_credential("alice", auth::CredentialRole::Operator, ALICE)
            .with_principal_credential("bob", auth::CredentialRole::Operator, BOB)
            .with_agent_credential("ops-bot", BOT)
            .with_state_inspector(fixture.clone());
        let server = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        let client = reqwest::Client::new();
        for _ in 0..30 {
            if client
                .get(format!("http://127.0.0.1:{port}/schematic"))
                .bearer_auth(ALICE)
                .send()
                .await
                .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let post = |token: &'static str, path: String, body: Value| {
            let client = client.clone();
            async move {
                let response = client
                    .post(format!("http://127.0.0.1:{port}{path}"))
                    .bearer_auth(token)
                    .header("x-ranvier-role", "operator")
                    .json(&body)
                    .send()
                    .await
                    .unwrap();
                let status = response.status();
                (status, response.json::<Value>().await.unwrap())
            }
        };
        let give_up = serde_json::json!({
            "action": {"action": "give_up", "fault": {"Fault": "x"}},
            "expected_revision": 4
        });
        let complete = serde_json::json!({
            "action": {"action": "complete"},
            "expected_revision": 4
        });

        // A dry run needs no principal; a write does.
        let mut dry = give_up.clone();
        dry["dry_run"] = true.into();
        let (status, body) = post("shared-token-value", "/api/v1/actions/t1".into(), dry).await;
        assert_eq!(status, reqwest::StatusCode::OK);
        assert_eq!(body["applied"], false);
        let (status, body) = post(
            "shared-token-value",
            "/api/v1/actions/t1".into(),
            complete.clone(),
        )
        .await;
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "principal_required");

        // No approval needed: applied at once, by alice.
        let (status, body) = post(ALICE, "/api/v1/actions/t1".into(), complete.clone()).await;
        assert_eq!(status, reqwest::StatusCode::OK, "{body}");
        assert_eq!(body["applied"], true);
        assert_eq!(body["requested_by"], "alice");

        // Stale revision is reported as such.
        let mut stale = complete.clone();
        stale["expected_revision"] = 3.into();
        let (status, body) = post(ALICE, "/api/v1/actions/t1".into(), stale).await;
        assert_eq!(status, reqwest::StatusCode::CONFLICT);
        assert_eq!(body["error"], "stale_revision");

        // Approval needed: queued, not applied.
        let (status, body) = post(ALICE, "/api/v1/actions/t1".into(), give_up.clone()).await;
        assert_eq!(status, reqwest::StatusCode::ACCEPTED, "{body}");
        let id = body["approval"]["id"].as_str().unwrap().to_owned();
        let hash = body["approval"]["hash"].as_str().unwrap().to_owned();
        assert_eq!(body["approval"]["requested_by"], "alice");
        let listed = client
            .get(format!("http://127.0.0.1:{port}/api/v1/approvals"))
            .bearer_auth(BOB)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(listed["approvals"][0]["id"], id.as_str());

        let approve = |token: &'static str, hash: &str| {
            post(
                token,
                format!("/api/v1/approvals/{id}/approve"),
                serde_json::json!({ "hash": hash }),
            )
        };
        let (status, body) = approve(ALICE, &hash).await;
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "approver_is_requester");
        let (status, body) = approve(BOT, &hash).await;
        assert_eq!(status, reqwest::StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "agent_cannot_approve");
        let (status, body) = approve(BOB, "0000").await;
        assert_eq!(status, reqwest::StatusCode::CONFLICT);
        assert_eq!(body["error"], "approval_hash_mismatch");
        let (status, body) = approve(BOB, &hash).await;
        assert_eq!(status, reqwest::StatusCode::OK, "{body}");
        assert_eq!(body["requested_by"], "alice");
        assert_eq!(body["approved_by"], "bob");
        assert_eq!(body["approval_id"], id.as_str());
        let (status, body) = approve(BOB, &hash).await;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND, "single use: {body}");

        // An agent's request always waits, even for an action that needs none.
        let (status, body) = post(BOT, "/api/v1/actions/t1".into(), complete.clone()).await;
        assert_eq!(status, reqwest::StatusCode::ACCEPTED, "{body}");
        let bot_id = body["approval"]["id"].as_str().unwrap().to_owned();
        let (status, _) = post(
            BOB,
            format!("/api/v1/approvals/{bot_id}/reject"),
            Value::Null,
        )
        .await;
        assert_eq!(status, reqwest::StatusCode::OK);

        let applied: Vec<_> = fixture
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| !call.1)
            .cloned()
            .collect();
        assert_eq!(
            applied,
            vec![
                ("complete".into(), false, Some("alice".into()), None),
                (
                    "give_up".into(),
                    false,
                    Some("alice".into()),
                    Some("bob".into())
                ),
            ]
        );
        server.abort();
    }

    #[tokio::test]
    async fn production_ops_surface_needs_principals_and_keeps_internal_routes_hidden() {
        let refused = Inspector::new(Schematic::new("ops-prod"), 0)
            .with_mode("prod")
            .with_bearer_token("shared-token-value")
            .with_ops_surface();
        assert!(refused.validate_legacy_startup_policy().is_err());

        const ALICE: &str = "alice-token-0123456789";
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("ops-prod"), port)
            .with_mode("prod")
            .with_principal_credential("alice", auth::CredentialRole::Operator, ALICE)
            .with_ops_surface()
            .with_state_inspector(Arc::new(DiagnosisFixture));
        let server = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        let client = reqwest::Client::new();
        let get = |path: &'static str| {
            let client = client.clone();
            async move {
                client
                    .get(format!("http://127.0.0.1:{port}{path}"))
                    .bearer_auth(ALICE)
                    .send()
                    .await
                    .map(|r| r.status())
            }
        };
        for _ in 0..30 {
            if get("/healthz").await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(get("/api/v1/open").await.unwrap(), reqwest::StatusCode::OK);
        assert_eq!(
            get("/api/v1/approvals").await.unwrap(),
            reqwest::StatusCode::OK
        );
        // Other internal routes stay unmounted in production.
        assert_eq!(
            get("/api/v1/traces").await.unwrap(),
            reqwest::StatusCode::NOT_FOUND
        );
        assert_eq!(
            get("/api/v1/state/x").await.unwrap(),
            reqwest::StatusCode::NOT_FOUND
        );
        server.abort();
    }
}
