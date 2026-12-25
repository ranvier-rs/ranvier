//! Inspector: read a workflow's state and history, and act on a stopped one.
//!
//! Routes: `/healthz`, `/schematic`, `/metrics` and, on the internal or
//! operations surface, the `/api/v1/*` routes for stored state, open workflows,
//! diagnosis, operator actions, approvals, stalls, dead letters, stored traces
//! and lineage.

pub mod approval;
pub mod auth;
pub use auth::CredentialRole;
pub mod lineage;
pub mod metrics;
pub mod prometheus;
mod server;
pub mod stall;
pub mod trace_store;

use async_trait::async_trait;
use http::{HeaderMap, Request, StatusCode};
use hyper::body::Incoming;
use ranvier_core::cancellation::CancellationToken;
use ranvier_core::config::ResolvedRuntimeConfig;
use ranvier_core::event::DlqReader;
use ranvier_core::runtime_policy::{
    PolicyComponent, PolicyField, PolicyObservation, PolicyValue, RuntimeProfile,
    StartupPolicyCode, StartupPolicyContribution, StartupPolicyError, StartupPolicyProvider,
};
use ranvier_core::schematic::Schematic;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use server::{
    ApiRequest, Endpoint, HandlerResult, HttpResponse, Rejection, Surface, json, respond,
};
use std::collections::HashSet;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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

use tower::{Layer as _, service_fn};
use tower_http::cors::CorsLayer;
use tracing::{Id, Subscriber};
use tracing_subscriber::{
    Layer,
    layer::Context,
    registry::{LookupSpan, SpanRef},
};

const INSPECTOR_API_VERSION: &str = "1.0";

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
                expose_ops: true,
            },
            RuntimeProfile::Production => Self {
                expose_internal: false,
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

    /// Sensitive keys are masked unless an explicit mode says otherwise.
    fn mode(&self) -> RedactionMode {
        self.mode_override.unwrap_or(RedactionMode::Public)
    }

    fn is_sensitive_key(&self, key: &str) -> bool {
        let lowered = key.to_ascii_lowercase();
        self.sensitive_patterns
            .iter()
            .any(|pattern| lowered.contains(pattern))
    }
}

/// Start the Inspector Server.
pub struct Inspector {
    port: u16,
    bind_address: Option<IpAddr>,
    schematic: Arc<Mutex<Schematic>>,
    profile: RuntimeProfile,
    legacy_mode: Option<LegacyInspectorMode>,
    surface_policy: SurfacePolicy,
    auth_policy: AuthPolicy,
    redaction_policy: TelemetryRedactionPolicy,
    state_inspector: Option<Arc<dyn StateInspector>>,
    diagnosis_request: DiagnoseRequest,
    dlq_reader: Option<Arc<dyn DlqReader>>,
    bearer_auth: auth::BearerAuth,
    approval_ttl: std::time::Duration,
    approval_store: Option<Arc<dyn approval::ApprovalStore>>,
    ops_surface: bool,
    allow_unauthenticated: bool,
    trace_store: Option<Arc<dyn trace_store::TraceStore>>,
}

impl Inspector {
    pub fn new(schematic: Schematic, port: u16) -> Self {
        Self {
            port,
            bind_address: None,
            schematic: Arc::new(Mutex::new(schematic)),
            profile: RuntimeProfile::Development,
            legacy_mode: None,
            surface_policy: SurfacePolicy::for_profile(RuntimeProfile::Development),
            auth_policy: AuthPolicy::default(),
            redaction_policy: TelemetryRedactionPolicy::from_env(),
            state_inspector: None,
            diagnosis_request: DiagnoseRequest::default(),
            dlq_reader: None,
            bearer_auth: auth::BearerAuth::default(),
            approval_ttl: approval::DEFAULT_APPROVAL_TTL,
            approval_store: None,
            ops_surface: false,
            allow_unauthenticated: false,
            trace_store: None,
        }
    }

    pub fn with_dlq_reader(mut self, reader: Arc<dyn DlqReader>) -> Self {
        self.dlq_reader = Some(reader);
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

    /// Configure inspector route surface using `RANVIER_MODE=dev|prod`.
    ///
    /// - `dev` (default): serve the internal and operations routes
    /// - `prod`: serve only `/healthz`, `/schematic` and `/metrics`, plus the
    ///   operations routes with [`Inspector::with_ops_surface`]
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

    fn validated_bind_address(&self) -> IpAddr {
        self.bind_address.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
    }

    pub async fn serve(self) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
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
        self.serve_with_listener_inner(listener).await
    }

    /// Serve on a caller-owned listener with cooperative cancellation.
    pub async fn serve_with_listener_and_cancellation(
        self,
        listener: tokio::net::TcpListener,
        token: CancellationToken,
    ) -> Result<(), std::io::Error> {
        self.validate_legacy_startup_policy()?;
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
        let state = InspectorState {
            schematic: self.schematic.clone(),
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
            bearer_auth: bearer_auth.clone(),
            allow_unauthenticated: self.allow_unauthenticated,
            trace_store: self.trace_store,
        };

        let cors_layer = match profile {
            RuntimeProfile::Development => CorsLayer::permissive(),
            RuntimeProfile::Production => CorsLayer::new(),
        };

        let addr = listener.local_addr()?;
        tracing::info!("Ranvier Inspector listening on http://{}", addr);

        let routes = service_fn(move |request: Request<Incoming>| {
            let state = state.clone();
            async move { Ok::<_, Infallible>(handle(&state, request).await) }
        });
        let app = cors_layer.layer(routes);
        if bearer_auth_enabled {
            let app = server::require_bearer_auth(bearer_auth, app);
            server::serve(listener, app, lifecycle_token).await;
        } else {
            server::serve(listener, app, lifecycle_token).await;
        }
        Ok(())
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
        let public_redaction = PolicyField::new("public_redaction");
        let redaction_config_valid = PolicyField::new("redaction_config_valid");
        let mut violations = Vec::new();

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
        let public_redaction_mode = self.redaction_policy.mode();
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

/// An Inspector whose effective policy was accepted by core before startup.
#[must_use = "call serve() to start the validated Inspector"]
pub struct ValidatedInspector {
    inspector: Inspector,
}

impl ValidatedInspector {
    /// Initialize bounded in-memory state and bind only after policy validation.
    pub async fn serve(self) -> Result<(), std::io::Error> {
        let addr = SocketAddr::new(self.inspector.validated_bind_address(), self.inspector.port);
        let listener = tokio::net::TcpListener::bind(addr).await?;
        self.inspector.serve_with_listener_inner(listener).await
    }

    /// Start a validated Inspector with cooperative server/task ownership.
    pub async fn serve_with_cancellation(
        self,
        token: CancellationToken,
    ) -> Result<(), std::io::Error> {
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

/// Finds the route, checks access to it and runs its handler.
async fn handle(state: &InspectorState, request: Request<Incoming>) -> HttpResponse {
    let policy = state.surface_policy;
    let served = |surface| match surface {
        Surface::Public => true,
        Surface::Internal => policy.expose_internal,
        Surface::Ops => policy.expose_ops || policy.expose_internal,
    };
    let route = match server::find_route(request.method(), request.uri().path(), served) {
        Ok(route) => route,
        Err(response) => return response,
    };
    let request = ApiRequest::new(request, route.parameter);
    let result = match check_access(state, route.surface, &request) {
        Ok(()) => dispatch(state, route.endpoint, request).await,
        Err(rejection) => Err(rejection),
    };
    match result {
        Ok(response) | Err(Rejection(response)) => response,
    }
}

fn check_access(
    state: &InspectorState,
    surface: Surface,
    request: &ApiRequest,
) -> Result<(), Rejection> {
    let headers = request.headers();
    if surface != Surface::Public {
        ensure_internal_access(headers, &state.auth_policy)?;
    }
    state.bearer_auth.validate(headers)?;
    Ok(())
}

async fn dispatch(
    state: &InspectorState,
    endpoint: Endpoint,
    request: ApiRequest,
) -> HandlerResult {
    match endpoint {
        Endpoint::Healthz => Ok(get_healthz(state)),
        Endpoint::Schematic => get_schematic(state, &request),
        Endpoint::Metrics => Ok(respond(
            StatusCode::OK,
            prometheus::CONTENT_TYPE,
            prometheus::render(),
        )),
        Endpoint::State => Ok(api_get_state(state, &request.parameter).await),
        Endpoint::Resume => api_post_resume(state, request).await,
        Endpoint::Dlq => Ok(api_get_dlq(state).await),
        Endpoint::Stalls => Ok(api_get_stalls()),
        Endpoint::StoredTraces => api_get_stored_traces(state).await,
        Endpoint::Lineage => api_get_lineage(state, &request.parameter).await,
        Endpoint::Open => api_get_open(state, &request).await,
        Endpoint::Diagnosis => Ok(api_get_diagnosis(state, &request.parameter).await),
        Endpoint::Action => api_post_action(state, request).await,
        Endpoint::Approvals => Ok(api_get_approvals(state).await),
        Endpoint::Approve => api_post_approve(state, request).await,
        Endpoint::Reject => api_post_reject(state, &request).await,
    }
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

fn redact(value: Value, policy: &TelemetryRedactionPolicy) -> Value {
    redact_json_value(value, policy.mode(), policy, None)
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

/// `GET /api/v1/open`: one page of open (not completed) traces of this
/// circuit. Same access rule as the state endpoint (operator or above).
async fn api_get_open(state: &InspectorState, request: &ApiRequest) -> HandlerResult {
    let request: OpenTraceRequest = request.query()?;
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => inspector.list_open(&request).await,
        None => Err(StateQueryError::NotConfigured),
    };
    let circuit = schematic_snapshot(state).name;
    match result {
        Ok(page) => {
            let mut body = serde_json::json!({
                "kind": "inspector.open.v1",
                "circuit": circuit,
            });
            if let (Some(body), Value::Object(page)) = (body.as_object_mut(), page) {
                body.extend(page);
            }
            Ok(json(StatusCode::OK, &body))
        }
        Err(error) => {
            if matches!(error, StateQueryError::StoreUnavailable { .. }) {
                tracing::warn!(code = error.code(), "Inspector open-trace query failed");
            }
            Ok(json(
                error.status(),
                &serde_json::json!({
                    "kind": "inspector.open.error.v1",
                    "error": error.code(),
                }),
            ))
        }
    }
}

/// `GET /api/v1/diagnosis/:trace_id`: read-only `ranvier.diagnosis.v1`.
/// The fault payload is omitted unless enabled, and redacted when sent.
async fn api_get_diagnosis(state: &InspectorState, trace_id: &str) -> HttpResponse {
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => inspector.diagnose(trace_id, &state.diagnosis_request).await,
        None => Err(StateQueryError::NotConfigured),
    };
    match result {
        Ok(mut diagnosis) => {
            if let Some(fault) = diagnosis.get_mut("fault") {
                if !state.diagnosis_request.include_fault {
                    *fault = Value::Null;
                } else if !fault.is_null() {
                    // Sensitive keys are masked unless
                    // RANVIER_TELEMETRY_REDACT_MODE explicitly says otherwise.
                    *fault = redact(fault.take(), &state.redaction_policy);
                }
            }
            json(StatusCode::OK, &diagnosis)
        }
        Err(error) => {
            if matches!(
                error,
                StateQueryError::StoreUnavailable { .. } | StateQueryError::Invalid { .. }
            ) {
                tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector diagnosis failed");
            }
            json(
                error.status(),
                &serde_json::json!({
                    "kind": "inspector.diagnosis.error.v1",
                    "error": error.code(),
                    "trace_id": trace_id,
                }),
            )
        }
    }
}

async fn api_get_state(state: &InspectorState, trace_id: &str) -> HttpResponse {
    let result = match state.state_inspector.as_ref() {
        Some(inspector) => inspector.get_state(trace_id).await,
        None => Err(StateQueryError::NotConfigured),
    };
    match result {
        Ok(snapshot) => json(
            StatusCode::OK,
            &serde_json::json!({
                "kind": "inspector.state.v1",
                "trace_id": trace_id,
                "revision": snapshot.revision,
                "reconciliation": snapshot.reconciliation,
                "trace": snapshot.trace,
            }),
        ),
        Err(error) => {
            // The reason can carry store details (hosts, statements); like
            // the runtime's persistence logs, only the code is logged.
            if matches!(
                error,
                StateQueryError::StoreUnavailable { .. } | StateQueryError::Invalid { .. }
            ) {
                tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector state query failed");
            }
            json(
                error.status(),
                &serde_json::json!({
                    "kind": "inspector.state.error.v1",
                    "error": error.code(),
                    "trace_id": trace_id,
                }),
            )
        }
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

async fn api_post_resume(state: &InspectorState, request: ApiRequest) -> HandlerResult {
    let principal = principal_of(request.authenticated()).map(|(name, _)| name);
    let trace_id = request.parameter.clone();
    let payload: ResumePayload = request.json().await?;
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
    Ok(match result {
        // Recorded, not resumed: a worker applies it when it next loads the trace.
        Ok(revision) => json(
            StatusCode::OK,
            &serde_json::json!({
                "kind": "inspector.intervention.v1",
                "trace_id": trace_id,
                "target_node": payload.target_node,
                "expected_event_sequence": revision,
            }),
        ),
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
            json(error.status(), &body)
        }
    })
}

fn principal_of(authenticated: Option<&auth::Authenticated>) -> Option<(String, bool)> {
    match authenticated {
        Some(auth::Authenticated::Principal {
            principal, agent, ..
        }) => Some((principal.clone(), *agent)),
        _ => None,
    }
}

fn require_principal(request: &ApiRequest) -> Result<(String, bool), Rejection> {
    principal_of(request.authenticated()).ok_or_else(|| {
        Rejection::from((
            StatusCode::FORBIDDEN,
            serde_json::json!({
                "kind": "inspector.action.error.v1",
                "error": "principal_required",
                "message": "write actions need a principal credential (with_principal_credential)"
            }),
        ))
    })
}

fn action_error_response(trace_id: &str, error: ActionError) -> HttpResponse {
    if matches!(error, ActionError::StoreUnavailable { .. }) {
        tracing::warn!(trace_id = %trace_id, code = error.code(), "Inspector action failed");
    }
    json(error.status(), &error.body(trace_id))
}

/// `POST /api/v1/actions/:trace_id`: dry run, request approval, or apply.
async fn api_post_action(state: &InspectorState, http: ApiRequest) -> HandlerResult {
    let caller = require_principal(&http);
    let trace_id = http.parameter.clone();
    let mut request: ActionRequest = http.json().await?;
    let Some(inspector) = state.state_inspector.clone() else {
        return Ok(action_error_response(&trace_id, ActionError::NotConfigured));
    };
    request.rerun_safe = state.diagnosis_request.rerun_safe.clone();
    request.approver = None;
    if request.dry_run {
        request.operator = caller.ok().map(|(name, _)| name);
        return Ok(match inspector.act(&trace_id, &request).await {
            Ok(plan) => json(StatusCode::OK, &plan),
            Err(error) => action_error_response(&trace_id, error),
        });
    }
    let (principal, agent) = caller?;
    request.operator = Some(principal.clone());
    let mut planning = request.clone();
    planning.dry_run = true;
    let plan = match inspector.act(&trace_id, &planning).await {
        Ok(plan) => plan,
        Err(error) => return Ok(action_error_response(&trace_id, error)),
    };
    let needs_approval = plan["needs_approval"].as_bool().unwrap_or(true);
    if needs_approval || agent {
        let now = epoch_ms();
        let pending =
            approval::PendingApproval::new(&trace_id, &request, plan, now, state.approval_ttl);
        return Ok(match state.approvals.insert(pending.clone(), now).await {
            Ok(()) => {
                tracing::info!(trace_id = %trace_id, approval_id = %pending.id, requested_by = %principal, "Inspector action waits for approval");
                json(
                    StatusCode::ACCEPTED,
                    &serde_json::json!({
                        "kind": "inspector.approval.v1",
                        "status": "pending_approval",
                        "approval": pending,
                    }),
                )
            }
            Err(error) => json(
                error.status(),
                &serde_json::json!({
                    "kind": "inspector.approval.error.v1",
                    "error": error.code(),
                }),
            ),
        });
    }
    Ok(match inspector.act(&trace_id, &request).await {
        Ok(result) => {
            tracing::info!(trace_id = %trace_id, operator = %principal, "Inspector action applied");
            json(StatusCode::OK, &result)
        }
        Err(error) => action_error_response(&trace_id, error),
    })
}

/// `GET /api/v1/approvals`: pending action requests.
async fn api_get_approvals(state: &InspectorState) -> HttpResponse {
    match state.approvals.pending(epoch_ms()).await {
        Ok(approvals) => json(
            StatusCode::OK,
            &serde_json::json!({
                "kind": "inspector.approvals.v1",
                "approvals": approvals,
            }),
        ),
        Err(error) => json(
            error.status(),
            &serde_json::json!({
                "kind": "inspector.approval.error.v1",
                "error": error.code(),
            }),
        ),
    }
}

#[derive(Debug, Deserialize)]
struct ApprovePayload {
    hash: String,
}

/// `POST /api/v1/approvals/:id/approve`: a second person applies the action.
async fn api_post_approve(state: &InspectorState, request: ApiRequest) -> HandlerResult {
    let caller = require_principal(&request);
    let id = request.parameter.clone();
    let payload: ApprovePayload = request.json().await?;
    let (approver, agent) = caller?;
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
            return Ok(json(
                error.status(),
                &serde_json::json!({
                    "kind": "inspector.approval.error.v1",
                    "error": error.code(),
                    "approval_id": id,
                }),
            ));
        }
    };
    let Some(inspector) = state.state_inspector.clone() else {
        return Ok(action_error_response(
            &pending.trace_id,
            ActionError::NotConfigured,
        ));
    };
    let mut request = pending.to_request();
    request.rerun_safe = state.diagnosis_request.rerun_safe.clone();
    request.dry_run = false;
    request.approver = Some(approver.clone());
    Ok(match inspector.act(&pending.trace_id, &request).await {
        Ok(mut result) => {
            tracing::info!(trace_id = %pending.trace_id, approval_id = %id, approver = %approver, "Inspector action approved and applied");
            result["approval_id"] = id.into();
            json(StatusCode::OK, &result)
        }
        Err(error) => action_error_response(&pending.trace_id, error),
    })
}

/// `POST /api/v1/approvals/:id/reject`: withdraw or reject a request.
async fn api_post_reject(state: &InspectorState, request: &ApiRequest) -> HandlerResult {
    let (principal, _) = require_principal(request)?;
    let id = &request.parameter;
    Ok(match state.approvals.remove(id).await {
        Ok(pending) => {
            tracing::info!(trace_id = %pending.trace_id, approval_id = %id, by = %principal, "Inspector action request rejected");
            json(
                StatusCode::OK,
                &serde_json::json!({
                    "kind": "inspector.approval.v1",
                    "status": "rejected",
                    "approval_id": id,
                    "rejected_by": principal,
                }),
            )
        }
        Err(error) => json(
            error.status(),
            &serde_json::json!({
                "kind": "inspector.approval.error.v1",
                "error": error.code(),
                "approval_id": id,
            }),
        ),
    })
}

async fn api_get_dlq(state: &InspectorState) -> HttpResponse {
    match &state.dlq_reader {
        Some(reader) => {
            let letters = reader
                .list_dead_letters(None, 100)
                .await
                .unwrap_or_default();
            let count = reader.count_dead_letters().await.unwrap_or(0);
            inspector_envelope(
                "inspector.dlq.v1",
                serde_json::json!({
                    "total": count,
                    "items": letters
                }),
            )
        }
        None => inspector_envelope(
            "inspector.dlq.v1",
            serde_json::json!({
                "total": 0,
                "items": [],
                "note": "No DLQ reader configured"
            }),
        ),
    }
}

fn api_get_stalls() -> HttpResponse {
    let stalls = stall::detect_stalls();
    inspector_envelope(
        "inspector.stalls.v1",
        serde_json::json!({
            "count": stalls.len(),
            "stalls": stalls
        }),
    )
}

#[derive(Clone)]
struct InspectorState {
    schematic: Arc<Mutex<Schematic>>,
    profile: RuntimeProfile,
    surface_policy: SurfacePolicy,
    auth_policy: AuthPolicy,
    redaction_policy: TelemetryRedactionPolicy,
    state_inspector: Option<Arc<dyn StateInspector>>,
    diagnosis_request: DiagnoseRequest,
    approvals: Arc<dyn approval::ApprovalStore>,
    approval_ttl: std::time::Duration,
    dlq_reader: Option<Arc<dyn DlqReader>>,
    bearer_auth: auth::BearerAuth,
    allow_unauthenticated: bool,
    trace_store: Option<Arc<dyn trace_store::TraceStore>>,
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

/// Per-span data stored in span extensions by [`InspectorLayer`].
struct SpanData {
    /// `ranvier.node` of a Node span, `ranvier.circuit` of a Circuit span.
    name: Option<String>,
    outcome_kind: Option<String>,
    /// First entry. A span is entered again on every poll of its future, so
    /// later entries must not move the start.
    started_at: Option<Instant>,
}

impl tracing::field::Visit for SpanData {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "ranvier.node" | "ranvier.circuit" => self.name = Some(value.to_string()),
            "ranvier.outcome_kind" => self.outcome_kind = Some(value.to_string()),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        // Most fields of a span are not used here: format only those that are.
        if matches!(
            field.name(),
            "ranvier.node" | "ranvier.circuit" | "ranvier.outcome_kind"
        ) {
            // `%Display` fields arrive here; their Debug impl delegates to Display.
            self.record_str(field, &format!("{value:?}"));
        }
    }
}

/// Decrements the active-execution gauge when its Circuit span closes.
struct ActiveCircuit;

static ACTIVE_CIRCUITS: AtomicU64 = AtomicU64::new(0);

/// Circuit executions in progress in this process (`ranvier_active_traces`).
pub(crate) fn active_circuits() -> u64 {
    ACTIVE_CIRCUITS.load(Ordering::Relaxed)
}

/// The name of the enclosing Circuit span, if [`InspectorLayer`] saw it.
fn parent_circuit<S>(span: &SpanRef<'_, S>) -> Option<String>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    span.scope().skip(1).find_map(|parent| {
        (parent.name() == "Circuit").then(|| {
            parent
                .extensions()
                .get::<SpanData>()
                .and_then(|data| data.name.clone())
        })?
    })
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// `tracing` layer that feeds `/metrics` and `/api/v1/stalls` from the
/// runtime's Circuit and Node spans.
pub struct InspectorLayer;

impl<S> Layer<S> for InspectorLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &tracing::span::Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        if span.name() != "Node" && span.name() != "Circuit" {
            return;
        }
        let mut data = SpanData {
            name: None,
            outcome_kind: None,
            started_at: None,
        };
        attrs.record(&mut data);
        let mut extensions = span.extensions_mut();
        extensions.insert(data);
        if span.name() == "Circuit" {
            ACTIVE_CIRCUITS.fetch_add(1, Ordering::Relaxed);
            extensions.insert(ActiveCircuit);
        }
    }

    fn on_record(&self, id: &Id, values: &tracing::span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(data) = span.extensions_mut().get_mut::<SpanData>()
        {
            values.record(data);
        }
    }

    fn on_enter(&self, id: &Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(id) else { return };
        if span.name() != "Node" {
            return;
        }
        let node = {
            let mut extensions = span.extensions_mut();
            let Some(data) = extensions.get_mut::<SpanData>() else {
                return;
            };
            if data.started_at.is_some() {
                return;
            }
            data.started_at = Some(Instant::now());
            data.name.clone()
        };
        if let Some(node) = node {
            let circuit = parent_circuit(&span).unwrap_or_default();
            stall::register_node(id.into_u64().to_string(), node, circuit);
        }
    }

    fn on_close(&self, id: Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else { return };
        if span.name() == "Circuit" {
            if span.extensions_mut().remove::<ActiveCircuit>().is_some() {
                ACTIVE_CIRCUITS.fetch_sub(1, Ordering::Relaxed);
            }
            return;
        }
        if span.name() != "Node" {
            return;
        }
        stall::unregister_node(&id.into_u64().to_string());
        let (node, duration_ms, is_error) = {
            let extensions = span.extensions();
            let Some(data) = extensions.get::<SpanData>() else {
                return;
            };
            (
                data.name.clone(),
                data.started_at
                    .map_or(0, |started| started.elapsed().as_millis() as u64),
                data.outcome_kind.as_deref() == Some("Fault"),
            )
        };
        if let Some(node) = node {
            let circuit = parent_circuit(&span);
            metrics::record_global_node_exit(
                circuit.as_deref().unwrap_or("default"),
                &node,
                duration_ms,
                is_error,
            );
        }
    }
}

fn get_healthz(state: &InspectorState) -> HttpResponse {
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
                "ops": state.surface_policy.expose_ops || state.surface_policy.expose_internal
            }
        }),
    )
}

fn get_schematic(state: &InspectorState, request: &ApiRequest) -> HandlerResult {
    ensure_public_access(request.headers(), &state.auth_policy)?;
    Ok(json(StatusCode::OK, &schematic_snapshot(state)))
}

fn inspector_envelope(kind: &'static str, data: Value) -> HttpResponse {
    json(
        StatusCode::OK,
        &serde_json::json!({
            "api_version": INSPECTOR_API_VERSION,
            "kind": kind,
            "data": data
        }),
    )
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

fn policy_error(code: StatusCode, message: &'static str) -> (StatusCode, Value) {
    (code, serde_json::json!({ "error": message }))
}

fn ensure_public_access(
    headers: &HeaderMap,
    policy: &AuthPolicy,
) -> Result<(), (StatusCode, Value)> {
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
) -> Result<(), (StatusCode, Value)> {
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

async fn api_get_stored_traces(state: &InspectorState) -> HandlerResult {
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
            serde_json::json!({ "error": "trace_store_error", "message": e }),
        )
            .into()),
    }
}

async fn api_get_lineage(state: &InspectorState, trace_id: &str) -> HandlerResult {
    let Some(store) = &state.trace_store else {
        return Err((
            StatusCode::NOT_FOUND,
            serde_json::json!({ "error": "no_trace_store" }),
        )
            .into());
    };

    let trace = store.get(trace_id).await.map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            serde_json::json!({ "error": "trace_store_error", "message": e }),
        )
    })?;

    let Some(trace) = trace else {
        return Err((
            StatusCode::NOT_FOUND,
            serde_json::json!({ "error": "trace_not_found", "trace_id": trace_id }),
        )
            .into());
    };

    match lineage::extract_lineage(&trace) {
        Some(lin) => Ok(inspector_envelope(
            "inspector.lineage.v1",
            serde_json::to_value(&lin).unwrap_or_default(),
        )),
        None => Err((
            StatusCode::NOT_FOUND,
            serde_json::json!({
                "error": "no_lineage_data",
                "trace_id": trace_id,
                "note": "Trace has no timeline_json"
            }),
        )
            .into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use ranvier_core::cancellation::CancellationReason;
    use std::time::Duration;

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
    async fn managed_cancellation_stops_the_server() {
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
    fn production_policy_rejects_disabled_redaction() {
        let runtime = resolved(RuntimeProfile::Production, "");
        let mut inspector = Inspector::new(Schematic::new("unsafe-redaction"), 9090)
            .with_runtime_profile(RuntimeProfile::Production)
            .with_bind_address(IpAddr::V4(Ipv4Addr::LOCALHOST))
            .with_principal_credential("tester", auth::CredentialRole::Admin, "token-0123456789ab");
        inspector.redaction_policy.mode_override = Some(RedactionMode::Off);
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();
        let codes = error.report().violation_codes().collect::<Vec<_>>();

        assert!(codes.contains(&StartupPolicyCode::ConfigValueInvalid));
    }

    #[test]
    fn malformed_redaction_configuration_fails_in_development() {
        let runtime = resolved(RuntimeProfile::Development, "");
        let mut inspector = Inspector::new(Schematic::new("invalid-policy-env"), 9090)
            .with_runtime_profile(RuntimeProfile::Development);
        inspector.redaction_policy.valid = false;
        let error = runtime.validate_startup(&[&inspector]).unwrap_err();

        assert_eq!(error.unacknowledged_count(), 1);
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
            );
        let report = runtime.validate_startup(&[&inspector]).unwrap();
        let serialized = serde_json::to_string(&report).unwrap();

        assert!(!serialized.contains("sentinel-secret-token"));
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
    fn redaction_masks_sensitive_keys_unless_turned_off() {
        let mut policy = TelemetryRedactionPolicy::default();
        let src = serde_json::json!({
            "email": "user@example.com",
            "summary": { "ok": true }
        });

        let masked = redact(src.clone(), &policy);
        assert_eq!(masked["email"], "[REDACTED]");
        assert_eq!(masked["summary"]["ok"].as_bool(), Some(true));

        policy.mode_override = Some(RedactionMode::Off);
        assert_eq!(redact(src, &policy)["email"], "user@example.com");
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

        let out = redact(src, &policy);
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

        let out = redact(src, &policy);
        assert_eq!(out["tenant_id"], "[REDACTED]");
        assert_eq!(out["trace_id"], "abc123");
    }

    #[tokio::test]
    async fn dev_mode_serves_the_kept_routes_and_not_the_removed_ones() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("dev-test"), port).with_mode("dev");
        let handle = tokio::spawn(async move {
            let _ = inspector.serve_with_listener(listener).await;
        });
        wait_ready(port).await;

        let client = reqwest::Client::new();
        for path in [
            "/healthz",
            "/schematic",
            "/metrics",
            "/api/v1/dlq",
            "/api/v1/stalls",
            "/api/v1/traces/stored",
            "/api/v1/approvals",
        ] {
            let response = client
                .get(format!("http://127.0.0.1:{port}{path}"))
                .send()
                .await
                .expect("kept route request");
            assert_eq!(response.status(), reqwest::StatusCode::OK, "{path}");
        }
        for path in REMOVED_ROUTES {
            let response = client
                .get(format!("http://127.0.0.1:{port}{path}"))
                .send()
                .await
                .expect("removed route request");
            assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND, "{path}");
        }

        handle.abort();
    }

    /// Development-time routes removed in 0.56.
    const REMOVED_ROUTES: [&str; 14] = [
        "/trace/public",
        "/trace/internal",
        "/events",
        "/quick-view",
        "/inspector/circuits",
        "/inspector/bus",
        "/inspector/timeline/latest",
        "/debug/pause/t",
        "/api/v1/traces",
        "/api/v1/traces/diff",
        "/api/v1/metrics",
        "/api/v1/events",
        "/api/v1/breakpoints",
        "/api/v1/routes",
    ];

    #[tokio::test]
    async fn prod_mode_hides_internal_routes() {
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
        for (path, expected) in [
            ("/healthz", reqwest::StatusCode::OK),
            ("/schematic", reqwest::StatusCode::OK),
            ("/metrics", reqwest::StatusCode::OK),
            ("/api/v1/state/bootstrap", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/dlq", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/stalls", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/traces/stored", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/lineage/t", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/open", reqwest::StatusCode::NOT_FOUND),
            ("/api/v1/approvals", reqwest::StatusCode::NOT_FOUND),
        ] {
            let response = client
                .get(format!("http://127.0.0.1:{port}{path}"))
                .header("Authorization", "Bearer prod-principal-token")
                .send()
                .await
                .expect("production route request");
            assert_eq!(response.status(), expected, "{path}");
        }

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
        assert_eq!(body["data"]["routes"]["ops"].as_bool(), Some(false));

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
            .get(format!("http://127.0.0.1:{port}/api/v1/stalls"))
            .header("X-Ranvier-Role", "viewer")
            .send()
            .await
            .expect("viewer internal request");
        assert_eq!(viewer_internal.status(), reqwest::StatusCode::FORBIDDEN);

        let operator_no_tenant = client
            .get(format!("http://127.0.0.1:{port}/api/v1/stalls"))
            .header("X-Ranvier-Role", "operator")
            .send()
            .await
            .expect("operator internal request");
        assert_eq!(operator_no_tenant.status(), reqwest::StatusCode::FORBIDDEN);

        let operator_with_tenant = client
            .get(format!("http://127.0.0.1:{port}/api/v1/stalls"))
            .header("X-Ranvier-Role", "operator")
            .header("X-Ranvier-Tenant", "team-a")
            .send()
            .await
            .expect("operator internal with tenant request");
        assert_eq!(operator_with_tenant.status(), reqwest::StatusCode::OK);

        handle.abort();
    }

    /// M428 `STATE-QUERY-RESULT-CONTRACT-01`: `inspector.state.v1` carries the
    /// revision and the reconciliation class, and each failure has its own status and code without the internal reason.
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
                "trace": {
                    "trace_id": "state-contract-trace",
                    "private_payload": "test-state"
                }
            })
        );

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
                    "trace_id": trace_id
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
    async fn state_routes_enforce_internal_access_policy() {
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
        ];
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
            for (case, token, role, tenant, expected_status) in denied_cases {
                let response =
                    send_state_route_request(&client, method.clone(), &url, token, role, tenant)
                        .await;
                assert_eq!(
                    response.status(),
                    expected_status,
                    "{case} should be rejected for {path}"
                );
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

    async fn serve_echo(auth: auth::BearerAuth) -> (u16, tokio::task::JoinHandle<()>) {
        let echo = service_fn(|request: Request<Incoming>| async move {
            let get = |name: &str| {
                request
                    .headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            Ok::<_, Infallible>(json(
                StatusCode::OK,
                &serde_json::json!({
                    "role": get("x-ranvier-role"),
                    "principal": get(PRINCIPAL_HEADER),
                }),
            ))
        });
        let (port, listener) = reserve_listener();
        let app = server::require_bearer_auth(auth, echo);
        let handle = tokio::spawn(server::serve(listener, app, None));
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

    /// A future's span is entered on every poll. The node's latency and stall
    /// time count from the first entry, not from the last poll.
    #[tokio::test]
    async fn node_time_counts_from_the_first_poll() {
        use tracing::Instrument as _;
        use tracing_subscriber::prelude::*;

        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(layer()));
        let circuit = tracing::info_span!("Circuit", ranvier.circuit = "first-poll");
        let before = active_circuits();
        async {
            let node = tracing::info_span!(
                "Node",
                ranvier.node = "slow",
                ranvier.outcome_kind = tracing::field::Empty
            );
            async {
                for _ in 0..4 {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            }
            .instrument(node.clone())
            .await;
            node.record("ranvier.outcome_kind", "Fault");
        }
        .instrument(circuit)
        .await;

        let snapshot = metrics::snapshot_circuit("first-poll").expect("circuit metrics");
        let node = &snapshot.nodes["slow"];
        assert_eq!((node.sample_count, node.error_count), (1, 1));
        assert!(
            node.latency_p50 >= 150.0,
            "latency covers all polls: {}",
            node.latency_p50
        );
        assert!(active_circuits() <= before.max(1), "the gauge goes down");
    }

    /// Status codes and headers that clients of the Inspector rely on.
    #[tokio::test]
    async fn malformed_requests_get_distinct_statuses() {
        let (port, listener) = reserve_listener();
        let inspector = Inspector::new(Schematic::new("wire-contract"), port)
            .with_mode("dev")
            .with_state_inspector(Arc::new(TestStateInspector::default()))
            .with_bearer_token("wire-contract-token");
        let handle = tokio::spawn(inspector.serve_with_listener(listener));
        wait_ready(port).await;

        let client = reqwest::Client::new();
        let url = |path: &str| format!("http://127.0.0.1:{port}{path}");
        let resume = url("/api/v1/state/trace-1/resume");
        let too_large = format!("{{\"target_node\":\"{}\"}}", "x".repeat(2 * 1024 * 1024));
        for (content_type, body, expected) in [
            (None, "{}", 415),
            (Some("text/plain"), "{}", 415),
            (Some("application/json"), "{", 400),
            (Some("application/json"), "{}", 422),
            (Some("application/json"), too_large.as_str(), 413),
            (
                Some("application/json; charset=utf-8"),
                r#"{"target_node":"charge","force":false}"#,
                200,
            ),
        ] {
            let mut request = client
                .post(&resume)
                .bearer_auth("wire-contract-token")
                .body(body.to_owned());
            if let Some(content_type) = content_type {
                request = request.header("content-type", content_type);
            }
            let response = request.send().await.expect("resume request");
            assert_eq!(
                response.status().as_u16(),
                expected,
                "{content_type:?} {}",
                &body[..body.len().min(40)]
            );
        }

        // Authentication comes before routing; OPTIONS (CORS preflight) skips it.
        let unknown = url("/api/v1/unknown");
        let anonymous = client.get(&unknown).send().await.expect("anonymous");
        assert_eq!(anonymous.status().as_u16(), 401);
        let known_caller = client.get(&unknown).bearer_auth("wire-contract-token");
        assert_eq!(known_caller.send().await.expect("404").status(), 404);
        let preflight = client
            .request(reqwest::Method::OPTIONS, &resume)
            .header("origin", "http://localhost:5173")
            .header("access-control-request-method", "POST")
            .send()
            .await
            .expect("preflight");
        assert_eq!(preflight.status().as_u16(), 200);
        assert_eq!(preflight.headers()["access-control-allow-origin"], "*");

        let wrong_method = client.get(&resume).bearer_auth("wire-contract-token");
        let wrong_method = wrong_method.send().await.expect("405");
        assert_eq!(wrong_method.status().as_u16(), 405);
        assert_eq!(wrong_method.headers()["allow"], "POST");

        let bad_query = url("/api/v1/open?limit=many");
        let bad_query = client.get(bad_query).bearer_auth("wire-contract-token");
        assert_eq!(bad_query.send().await.expect("query").status(), 400);

        let head = client
            .head(url("/schematic"))
            .bearer_auth("wire-contract-token")
            .send()
            .await
            .expect("head");
        assert_eq!(head.status().as_u16(), 200);
        assert_eq!(head.headers()["content-type"], "application/json");
        assert!(head.bytes().await.expect("no body").is_empty());

        handle.abort();
    }
}
