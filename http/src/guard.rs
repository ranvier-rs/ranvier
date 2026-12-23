//! # Guards
//!
//! A guard reads the request before the Axon runs, writes domain facts into
//! the [`Bus`] or rejects the request. Two guards ship with this crate:
//!
//! | Guard | Reads | Writes |
//! |---|---|---|
//! | [`AuthGuard`] | the `Authorization` header, an API key header or a cookie | [`IamIdentity`] |
//! | [`IdempotencyGuard`] | the `Idempotency-Key` header | a replayed response |
//!
//! Everything that only concerns HTTP (CORS, compression, request ids, body
//! limits, access logs, security headers) is a tower layer: see
//! [`HttpIngress::layer`](crate::ingress::HttpIngress::layer).
//!
//! ## Order within a request
//!
//! ```text
//! tower layers → Bus injectors → guards → body parsing → Axon → response
//! ```
//!
//! Implement [`GuardIntegration`] to add an application guard.

use async_trait::async_trait;
use bytes::Bytes;
use ranvier_core::bus::Bus;
use ranvier_core::iam::{IamIdentity, IamPolicy, enforce_policy};
use ranvier_core::outcome::Outcome;
use ranvier_core::transition::Transition;
use serde::{Deserialize, Serialize};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use subtle::ConstantTimeEq;

use crate::extract::CookieJar;

/// Function that extracts HTTP request data into the Bus.
pub type BusInjectorFn = Arc<dyn Fn(&http::request::Parts, &mut Bus) + Send + Sync + 'static>;

/// Function that reads Bus data and modifies response headers.
pub type ResponseExtractorFn = Arc<dyn Fn(&Bus, &mut http::HeaderMap) + Send + Sync + 'static>;

/// Function that sees the finished response body, and may replace it.
///
/// It runs after the Axon, with the response head (status and headers) and the
/// collected body. Rejected and replayed requests do not reach it.
pub type ResponseBodyTransformFn =
    Arc<dyn Fn(&Bus, &http::response::Parts, Bytes) -> Bytes + Send + Sync + 'static>;

/// A guard rejection with an HTTP status code and message.
///
/// Guards return this instead of a plain error string so the HTTP layer
/// can respond with the correct status code (e.g., 401, 403, 413, 429).
#[derive(Debug, Clone)]
pub struct GuardRejection {
    pub status: http::StatusCode,
    pub message: String,
}

impl GuardRejection {
    pub fn new(status: http::StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(http::StatusCode::FORBIDDEN, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(http::StatusCode::UNAUTHORIZED, message)
    }

    pub fn too_many_requests(message: impl Into<String>) -> Self {
        Self::new(http::StatusCode::TOO_MANY_REQUESTS, message)
    }

    pub fn payload_too_large(message: impl Into<String>) -> Self {
        Self::new(http::StatusCode::PAYLOAD_TOO_LARGE, message)
    }
}

/// A type-erased guard executor that can run guard logic against a Bus.
///
/// Guards read from and write to the Bus. If the guard rejects the request,
/// it returns `Err(GuardRejection)` which will be converted to an HTTP error response
/// with the appropriate status code.
#[async_trait]
pub trait GuardExec: Send + Sync {
    /// Execute guard logic against the Bus.
    ///
    /// Returns `Ok(())` if the request passes, or `Err(GuardRejection)` if rejected.
    async fn exec_guard(&self, bus: &mut Bus) -> Result<(), GuardRejection>;

    /// Human-readable label for visibility/introspection surfaces.
    fn guard_label(&self) -> String {
        short_type_name(std::any::type_name::<Self>())
    }
}

/// Wrapper that adapts a `Transition<(), ()>` Guard into a [`GuardExec`].
///
/// The `default_status` is used when the Guard's error message does not start
/// with a 3-digit HTTP status code. Guards can override by prefixing their
/// error messages with `"NNN "` (e.g., `"401 Unauthorized: missing token"`).
struct TransitionGuardExec<G> {
    guard: G,
    default_status: http::StatusCode,
}

/// Parse an optional status code prefix from a Guard error message.
///
/// If the message starts with `"NNN "` where NNN is a valid HTTP status code,
/// returns `(StatusCode, rest_of_message)`. Otherwise returns the default status.
fn parse_status_prefix(msg: &str, default: http::StatusCode) -> (http::StatusCode, String) {
    if msg.len() >= 4 && msg.as_bytes()[3] == b' ' {
        if let Ok(code) = msg[..3].parse::<u16>() {
            if let Ok(status) = http::StatusCode::from_u16(code) {
                return (status, msg[4..].to_string());
            }
        }
    }
    (default, msg.to_string())
}

#[async_trait]
impl<G> GuardExec for TransitionGuardExec<G>
where
    G: Transition<(), (), Error = String, Resources = ()> + Send + Sync + 'static,
{
    async fn exec_guard(&self, bus: &mut Bus) -> Result<(), GuardRejection> {
        match self.guard.run((), &(), bus).await {
            Outcome::Next(_) => Ok(()),
            Outcome::Fault(e) => {
                let (status, message) = parse_status_prefix(&e, self.default_status);
                Err(GuardRejection { status, message })
            }
            _ => Ok(()),
        }
    }

    fn guard_label(&self) -> String {
        short_type_name(std::any::type_name::<G>())
    }
}

/// The registration of one guard: its executor and its request and response hooks.
pub struct RegisteredGuard {
    pub(crate) label: String,
    pub(crate) security_scheme_hint: Option<String>,
    pub(crate) bus_injectors: Vec<BusInjectorFn>,
    pub(crate) response_extractor: Option<ResponseExtractorFn>,
    pub(crate) response_body_transform: Option<ResponseBodyTransformFn>,
    pub(crate) exec: Arc<dyn GuardExec>,
}

impl RegisteredGuard {
    /// Register an executor without request or response hooks.
    pub fn new(exec: impl GuardExec + 'static) -> Self {
        Self {
            label: exec.guard_label(),
            security_scheme_hint: None,
            bus_injectors: Vec::new(),
            response_extractor: None,
            response_body_transform: None,
            exec: Arc::new(exec),
        }
    }

    /// Read request data into the Bus before the guards run.
    pub fn inject(
        mut self,
        injector: impl Fn(&http::request::Parts, &mut Bus) + Send + Sync + 'static,
    ) -> Self {
        self.bus_injectors.push(Arc::new(injector));
        self
    }

    /// Write Bus data into the response headers, on rejections too.
    pub fn extract(
        mut self,
        extractor: impl Fn(&Bus, &mut http::HeaderMap) + Send + Sync + 'static,
    ) -> Self {
        self.response_extractor = Some(Arc::new(extractor));
        self
    }

    /// See, and possibly replace, the finished response body.
    pub fn transform_body(
        mut self,
        transform: impl Fn(&Bus, &http::response::Parts, Bytes) -> Bytes + Send + Sync + 'static,
    ) -> Self {
        self.response_body_transform = Some(Arc::new(transform));
        self
    }
}

/// Trait for Guards that integrate with HttpIngress.
///
/// Implementors define how HTTP request data flows into the Bus (injectors),
/// how Bus data flows into HTTP responses (extractors), and provide a
/// type-erased guard executor for the request pipeline.
///
/// # Example
///
/// ```rust,ignore
/// Ranvier::http()
///     .guard(AuthGuard::<()>::bearer(vec!["secret".into()]))
///     .get("/api/data", data_circuit)
///     .run(())
///     .await
/// ```
pub trait GuardIntegration: Send + Sync + 'static {
    /// Human-readable label used by route/guard introspection surfaces.
    fn guard_label(&self) -> String {
        short_type_name(std::any::type_name::<Self>())
    }

    /// Optional OpenAPI security-scheme hint exposed through route descriptors.
    fn security_scheme_hint(&self) -> Option<String> {
        None
    }

    /// Consume self and produce a complete guard registration.
    fn register(self) -> RegisteredGuard;
}

fn short_type_name(full: &str) -> String {
    let without_generics = full.split('<').next().unwrap_or(full);
    without_generics
        .rsplit("::")
        .next()
        .unwrap_or(without_generics)
        .to_string()
}

/// Register a guard and record its label for later introspection.
pub fn register_guard<G>(guard: G) -> RegisteredGuard
where
    G: GuardIntegration,
{
    let label = guard.guard_label();
    let security_scheme_hint = guard.security_scheme_hint();
    let mut registration = guard.register();
    registration.label = label;
    registration.security_scheme_hint = security_scheme_hint;
    registration
}

// ---------------------------------------------------------------------------
// AuthGuard
// ---------------------------------------------------------------------------

/// The raw credential of the request, as [`AuthGuard`] reads it from the Bus.
#[derive(Debug, Clone)]
pub struct AuthorizationHeader(pub String);

/// Authentication strategy for [`AuthGuard`].
pub enum AuthStrategy {
    /// Bearer token authentication.
    ///
    /// Compares the request's `Authorization: Bearer <token>` against a set
    /// of valid tokens using constant-time comparison to prevent timing attacks.
    Bearer { tokens: Vec<String> },

    /// API key authentication from a custom header.
    ///
    /// Validates the value of `header_name` against a set of valid keys
    /// using constant-time comparison.
    ApiKey {
        header_name: String,
        valid_keys: Vec<String>,
    },

    /// Custom authentication via a validator function.
    ///
    /// The function receives the raw credential (the whole `Authorization`
    /// header value, or the cookie value) and returns either a verified
    /// [`IamIdentity`] or an error message. A missing credential arrives as
    /// an empty string.
    Custom {
        validator: Arc<dyn Fn(&str) -> Result<IamIdentity, String> + Send + Sync + 'static>,
    },
}

impl Clone for AuthStrategy {
    fn clone(&self) -> Self {
        match self {
            Self::Bearer { tokens } => Self::Bearer {
                tokens: tokens.clone(),
            },
            Self::ApiKey {
                header_name,
                valid_keys,
            } => Self::ApiKey {
                header_name: header_name.clone(),
                valid_keys: valid_keys.clone(),
            },
            Self::Custom { validator } => Self::Custom {
                validator: validator.clone(),
            },
        }
    }
}

impl std::fmt::Debug for AuthStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bearer { tokens } => f
                .debug_struct("Bearer")
                .field("token_count", &tokens.len())
                .finish(),
            Self::ApiKey {
                header_name,
                valid_keys,
            } => f
                .debug_struct("ApiKey")
                .field("header_name", header_name)
                .field("key_count", &valid_keys.len())
                .finish(),
            Self::Custom { .. } => f.debug_struct("Custom").finish(),
        }
    }
}

/// Where [`AuthGuard`] reads the credential from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CredentialSource {
    Header,
    Cookie(String),
    HeaderOrCookie(String),
}

/// Authentication guard — validates credentials and injects [`IamIdentity`]
/// into the Bus.
///
/// Supports Bearer token, API key, and custom authentication strategies.
/// Uses constant-time comparison (`subtle::ConstantTimeEq`) for Bearer and
/// API key validation to prevent timing attacks.
///
/// # Examples
///
/// ```rust,ignore
/// // Bearer token auth
/// Ranvier::http()
///     .guard(AuthGuard::bearer(vec!["secret-token".into()]))
///     .get("/api/protected", circuit)
///
/// // With role requirement
/// Ranvier::http()
///     .guard(AuthGuard::bearer(vec!["admin-token".into()])
///         .with_policy(IamPolicy::RequireRole("admin".into())))
///     .get("/api/admin", circuit)
///
/// // A JWT in a cookie, verified by the application
/// Ranvier::http()
///     .guard(AuthGuard::custom(verify_jwt).from_cookie("ACCESS_TOKEN"))
///     .get("/api/me", circuit)
/// ```
pub struct AuthGuard<T> {
    strategy: AuthStrategy,
    policy: IamPolicy,
    source: CredentialSource,
    security_scheme: Option<String>,
    _marker: PhantomData<T>,
}

impl<T> AuthGuard<T> {
    /// Create with a specific strategy and no policy enforcement.
    pub fn new(strategy: AuthStrategy) -> Self {
        Self {
            strategy,
            policy: IamPolicy::None,
            source: CredentialSource::Header,
            security_scheme: None,
            _marker: PhantomData,
        }
    }

    /// Bearer token authentication.
    pub fn bearer(tokens: Vec<String>) -> Self {
        Self::new(AuthStrategy::Bearer { tokens })
    }

    /// API key authentication from a custom header.
    pub fn api_key(header_name: impl Into<String>, valid_keys: Vec<String>) -> Self {
        Self::new(AuthStrategy::ApiKey {
            header_name: header_name.into(),
            valid_keys,
        })
    }

    /// Custom validator function.
    pub fn custom(
        validator: impl Fn(&str) -> Result<IamIdentity, String> + Send + Sync + 'static,
    ) -> Self {
        Self::new(AuthStrategy::Custom {
            validator: Arc::new(validator),
        })
    }

    /// Set the IAM policy to enforce after successful authentication.
    pub fn with_policy(mut self, policy: IamPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Read the credential from this cookie instead of a header.
    ///
    /// The validator gets the decoded cookie value; [`AuthGuard::bearer`]
    /// compares it with its tokens as it is, without a `Bearer ` prefix. A
    /// rejected request gets no `WWW-Authenticate` challenge.
    ///
    /// Browsers send cookies on cross-site requests too: protect routes that
    /// change state against CSRF, for example with `tower_http::csrf` or a
    /// `SameSite` cookie.
    pub fn from_cookie(mut self, name: impl Into<String>) -> Self {
        self.source = CredentialSource::Cookie(name.into());
        self
    }

    /// Read the header first and this cookie when the header is absent.
    ///
    /// A custom validator receives the header value with its scheme
    /// (`Bearer …`) and the cookie value without one.
    pub fn or_cookie(mut self, name: impl Into<String>) -> Self {
        self.source = CredentialSource::HeaderOrCookie(name.into());
        self
    }

    /// Name the OpenAPI security scheme of the routes behind this guard.
    ///
    /// Without it a bearer guard reports `bearerAuth`, a cookie guard
    /// `cookieAuth` and any other guard nothing.
    pub fn with_security_scheme(mut self, name: impl Into<String>) -> Self {
        self.security_scheme = Some(name.into());
        self
    }

    /// Returns the authentication strategy.
    pub fn strategy(&self) -> &AuthStrategy {
        &self.strategy
    }

    /// Returns the IAM policy.
    pub fn iam_policy(&self) -> &IamPolicy {
        &self.policy
    }
}

impl<T> Clone for AuthGuard<T> {
    fn clone(&self) -> Self {
        Self {
            strategy: self.strategy.clone(),
            policy: self.policy.clone(),
            source: self.source.clone(),
            security_scheme: self.security_scheme.clone(),
            _marker: PhantomData,
        }
    }
}

impl<T> std::fmt::Debug for AuthGuard<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthGuard")
            .field("strategy", &self.strategy)
            .field("policy", &self.policy)
            .field("source", &self.source)
            .finish()
    }
}

/// Constant-time comparison of two byte slices.
fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.ct_eq(b).into()
}

#[async_trait]
impl<T> Transition<T, T> for AuthGuard<T>
where
    T: Send + Sync + 'static,
{
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        let auth_value = bus.read::<AuthorizationHeader>().map(|h| h.0.clone());

        let identity = match &self.strategy {
            AuthStrategy::Bearer { tokens } => {
                let Some(auth) = auth_value else {
                    return Outcome::fault(
                        "401 Unauthorized: missing Authorization header".to_string(),
                    );
                };
                let Some(token) = auth.strip_prefix("Bearer ") else {
                    return Outcome::fault("401 Unauthorized: expected Bearer scheme".to_string());
                };
                let token = token.trim();
                let matched = tokens
                    .iter()
                    .any(|valid| ct_eq(token.as_bytes(), valid.as_bytes()));
                if !matched {
                    return Outcome::fault("401 Unauthorized: invalid bearer token".to_string());
                }
                IamIdentity::new("bearer-authenticated")
            }
            AuthStrategy::ApiKey { valid_keys, .. } => {
                let Some(key) = auth_value else {
                    return Outcome::fault("401 Unauthorized: missing API key".to_string());
                };
                let matched = valid_keys
                    .iter()
                    .any(|valid| ct_eq(key.as_bytes(), valid.as_bytes()));
                if !matched {
                    return Outcome::fault("401 Unauthorized: invalid API key".to_string());
                }
                IamIdentity::new("apikey-authenticated")
            }
            AuthStrategy::Custom { validator } => {
                let raw = auth_value.unwrap_or_default();
                match validator(&raw) {
                    Ok(identity) => identity,
                    Err(msg) => {
                        return Outcome::fault(format!("401 Unauthorized: {}", msg));
                    }
                }
            }
        };

        // Enforce IAM policy
        if let Err(e) = enforce_policy(&self.policy, &identity) {
            return Outcome::fault(format!("403 Forbidden: {}", e));
        }

        bus.insert_shared(identity);
        Outcome::next(input)
    }
}

impl<T> GuardIntegration for AuthGuard<T>
where
    T: Send + Sync + 'static,
{
    fn security_scheme_hint(&self) -> Option<String> {
        if self.security_scheme.is_some() {
            return self.security_scheme.clone();
        }
        match (&self.source, &self.strategy) {
            (CredentialSource::Cookie(_), _) => Some("cookieAuth".to_string()),
            (_, AuthStrategy::Bearer { .. }) => Some("bearerAuth".to_string()),
            _ => None,
        }
    }

    fn register(self) -> RegisteredGuard {
        let bearer = matches!(self.strategy, AuthStrategy::Bearer { .. });
        let header = match &self.strategy {
            AuthStrategy::ApiKey { header_name, .. } => header_name.clone(),
            _ => "authorization".to_string(),
        };
        let challenge = !matches!(self.source, CredentialSource::Cookie(_))
            && !matches!(self.strategy, AuthStrategy::ApiKey { .. });
        let source = self.source.clone();

        let registration = RegisteredGuard::new(TransitionGuardExec {
            guard: AuthGuard::<()> {
                strategy: self.strategy,
                policy: self.policy,
                source: self.source,
                security_scheme: None,
                _marker: PhantomData,
            },
            default_status: http::StatusCode::UNAUTHORIZED,
        })
        .inject(move |parts, bus| {
            let from_header = || {
                let value = parts.headers.get(header.as_str())?.to_str().ok()?;
                Some(value.to_string())
            };
            let from_cookie = |name: &str| {
                let jar = CookieJar::from_parts(parts);
                let value = jar.get(name)?;
                Some(if bearer {
                    format!("Bearer {value}")
                } else {
                    value.to_string()
                })
            };
            let credential = match &source {
                CredentialSource::Header => from_header(),
                CredentialSource::Cookie(name) => from_cookie(name),
                CredentialSource::HeaderOrCookie(name) => {
                    from_header().or_else(|| from_cookie(name))
                }
            };
            if let Some(credential) = credential {
                bus.insert(AuthorizationHeader(credential));
            }
        });
        if !challenge {
            return registration;
        }
        registration.extract(|bus, headers| {
            if bus.read::<IamIdentity>().is_none() {
                headers.insert(
                    http::header::WWW_AUTHENTICATE,
                    http::HeaderValue::from_static("Bearer"),
                );
            }
        })
    }
}

// ---------------------------------------------------------------------------
// IdempotencyGuard
// ---------------------------------------------------------------------------

/// Bus-injectable type representing the `Idempotency-Key` header value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdempotencyKey(pub String);

/// What an [`IdempotencyKey`] is unique within: the method and path of the
/// request. The same key on another endpoint is another request.
#[derive(Debug, Clone)]
struct IdempotencyScope(String);

/// The full cache key of this request, set when the guard finds no response.
#[derive(Debug, Clone)]
struct IdempotencyCacheKey(String);

/// The response stored for an idempotency key.
///
/// When the guard finds one, the ingress skips the Axon and answers with it,
/// plus an `Idempotency-Replayed: true` header.
#[derive(Debug, Clone)]
pub struct IdempotencyCachedResponse {
    /// Status of the first response.
    pub status: http::StatusCode,
    /// Content type of the first response.
    pub content_type: Option<http::HeaderValue>,
    /// Body of the first response.
    pub body: Bytes,
}

impl From<Vec<u8>> for IdempotencyCachedResponse {
    /// A `200 OK` JSON response with this body.
    fn from(body: Vec<u8>) -> Self {
        Self {
            status: http::StatusCode::OK,
            content_type: Some(http::HeaderValue::from_static("application/json")),
            body: body.into(),
        }
    }
}

/// TTL-based in-memory cache entry for idempotency.
struct IdempotencyCacheEntry {
    response: IdempotencyCachedResponse,
    expires_at: std::time::Instant,
}

/// Shared TTL-based in-memory cache for idempotency key tracking.
#[derive(Clone)]
pub struct IdempotencyCache {
    inner: Arc<std::sync::Mutex<std::collections::HashMap<String, IdempotencyCacheEntry>>>,
    ttl: std::time::Duration,
    max_entries: usize,
    ttl_pruned: Arc<AtomicU64>,
    capacity_evicted: Arc<AtomicU64>,
}

/// Capacity and retention counters for [`IdempotencyCache`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdempotencyCacheStats {
    pub current_entries: usize,
    pub max_entries: usize,
    pub ttl_pruned: u64,
    pub capacity_evicted: u64,
}

impl IdempotencyCache {
    pub const DEFAULT_MAX_ENTRIES: usize = 10_000;

    /// Create a new cache with the given TTL.
    pub fn new(ttl: std::time::Duration) -> Self {
        Self {
            inner: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            ttl,
            max_entries: Self::DEFAULT_MAX_ENTRIES,
            ttl_pruned: Arc::new(AtomicU64::new(0)),
            capacity_evicted: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Set a maximum number of cached idempotency responses.
    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.max_entries = max_entries;
        self
    }

    /// Look up a cached response by key. Returns `None` if not found or expired.
    pub fn get(&self, key: &str) -> Option<IdempotencyCachedResponse> {
        let mut cache = self.inner.lock().ok()?;
        let now = std::time::Instant::now();
        if let Some(entry) = cache.get(key) {
            if entry.expires_at > now {
                return Some(entry.response.clone());
            }
            if cache.remove(key).is_some() {
                self.ttl_pruned.fetch_add(1, Ordering::Relaxed);
            }
        }
        None
    }

    /// Insert a response into the cache.
    pub fn insert(&self, key: String, response: impl Into<IdempotencyCachedResponse>) {
        let response = response.into();
        if let Ok(mut cache) = self.inner.lock() {
            let now = std::time::Instant::now();
            // Lazy cleanup: remove a few expired entries on insert
            let expired: Vec<String> = cache
                .iter()
                .filter(|(_, e)| e.expires_at <= now)
                .take(5)
                .map(|(k, _)| k.clone())
                .collect();
            let expired_count = expired.len() as u64;
            for k in expired {
                cache.remove(&k);
            }
            if expired_count > 0 {
                self.ttl_pruned.fetch_add(expired_count, Ordering::Relaxed);
            }
            cache.insert(
                key,
                IdempotencyCacheEntry {
                    response,
                    expires_at: now + self.ttl,
                },
            );
            let mut evicted = 0u64;
            while cache.len() > self.max_entries {
                let Some(key_to_evict) = cache
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                if cache.remove(&key_to_evict).is_some() {
                    evicted = evicted.saturating_add(1);
                }
            }
            if evicted > 0 {
                self.capacity_evicted.fetch_add(evicted, Ordering::Relaxed);
            }
        }
    }

    /// Returns the configured TTL.
    pub fn ttl(&self) -> std::time::Duration {
        self.ttl
    }

    /// Returns the configured maximum entry count.
    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Returns capacity and retention counters.
    pub fn stats(&self) -> Option<IdempotencyCacheStats> {
        let cache = self.inner.lock().ok()?;
        Some(IdempotencyCacheStats {
            current_entries: cache.len(),
            max_entries: self.max_entries,
            ttl_pruned: self.ttl_pruned.load(Ordering::Relaxed),
            capacity_evicted: self.capacity_evicted.load(Ordering::Relaxed),
        })
    }
}

impl std::fmt::Debug for IdempotencyCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdempotencyCache")
            .field("ttl", &self.ttl)
            .field("max_entries", &self.max_entries)
            .finish()
    }
}

/// Idempotency guard — answers a repeated request with the first response,
/// from an in-memory TTL cache.
///
/// The key comes from the `Idempotency-Key` header and counts within one
/// method and path, and within one identity when [`AuthGuard`] ran before this
/// guard. Register it after `AuthGuard`.
///
/// Only successful (2xx) responses are stored, so a request that failed can be
/// sent again with the same key. The cache lives in this process and does not
/// hold back a second request that arrives while the first one still runs; a
/// workflow that must not run twice also needs its own durable key.
///
/// # Example
///
/// ```rust,ignore
/// use std::time::Duration;
///
/// Ranvier::http()
///     .post_with_guards("/api/orders", order_circuit, guards![
///         IdempotencyGuard::<()>::new(Duration::from_secs(300)),
///     ])
/// ```
pub struct IdempotencyGuard<T> {
    cache: IdempotencyCache,
    _marker: PhantomData<T>,
}

impl<T> IdempotencyGuard<T> {
    /// Create with a specific TTL for cached entries.
    pub fn new(ttl: std::time::Duration) -> Self {
        Self {
            cache: IdempotencyCache::new(ttl),
            _marker: PhantomData,
        }
    }

    /// 5-minute TTL (default for most APIs).
    pub fn ttl_5min() -> Self {
        Self::new(std::time::Duration::from_secs(300))
    }

    /// Set a maximum number of cached idempotency responses.
    pub fn with_max_entries(mut self, max_entries: usize) -> Self {
        self.cache = self.cache.with_max_entries(max_entries);
        self
    }

    /// Returns the configured TTL.
    pub fn ttl(&self) -> std::time::Duration {
        self.cache.ttl()
    }

    /// Returns the configured maximum entry count.
    pub fn max_entries(&self) -> usize {
        self.cache.max_entries()
    }

    /// Returns a reference to the internal cache.
    pub fn cache(&self) -> &IdempotencyCache {
        &self.cache
    }

    /// Clone the guard configuration as `IdempotencyGuard<()>` for type-erased execution.
    pub fn clone_as_unit(&self) -> IdempotencyGuard<()> {
        IdempotencyGuard {
            cache: self.cache.clone(),
            _marker: PhantomData,
        }
    }
}

impl<T> Clone for IdempotencyGuard<T> {
    fn clone(&self) -> Self {
        Self {
            cache: self.cache.clone(),
            _marker: PhantomData,
        }
    }
}

impl<T> std::fmt::Debug for IdempotencyGuard<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdempotencyGuard")
            .field("ttl", &self.cache.ttl())
            .field("max_entries", &self.cache.max_entries())
            .finish()
    }
}

#[async_trait]
impl<T> Transition<T, T> for IdempotencyGuard<T>
where
    T: Send + Sync + 'static,
{
    type Error = String;
    type Resources = ();

    async fn run(
        &self,
        input: T,
        _resources: &Self::Resources,
        bus: &mut Bus,
    ) -> Outcome<T, Self::Error> {
        let Some(key) = bus.read::<IdempotencyKey>().map(|k| k.0.clone()) else {
            return Outcome::next(input);
        };

        let cache_key = match (bus.read::<IdempotencyScope>(), bus.read::<IamIdentity>()) {
            (None, None) => key,
            (scope, identity) => {
                // JSON keeps the parts apart whatever characters they contain.
                let scope = scope.map(|scope| scope.0.as_str());
                let subject = identity.map(|identity| identity.subject.as_str());
                serde_json::json!([scope, subject, key]).to_string()
            }
        };
        match self.cache.get(&cache_key) {
            Some(response) => {
                tracing::debug!("idempotency cache hit");
                bus.insert(response);
            }
            None => {
                tracing::debug!("idempotency cache miss");
                bus.insert(IdempotencyCacheKey(cache_key));
            }
        }

        Outcome::next(input)
    }
}

impl<T> GuardIntegration for IdempotencyGuard<T>
where
    T: Send + Sync + 'static,
{
    fn register(self) -> RegisteredGuard {
        let cache = self.cache.clone();
        RegisteredGuard::new(TransitionGuardExec {
            guard: self.clone_as_unit(),
            default_status: http::StatusCode::INTERNAL_SERVER_ERROR,
        })
        .inject(|parts, bus| {
            if let Some(key) = parts.headers.get("idempotency-key")
                && let Ok(key) = key.to_str()
            {
                bus.insert(IdempotencyKey(key.to_string()));
                bus.insert(IdempotencyScope(format!(
                    "{} {}",
                    parts.method,
                    parts.uri.path()
                )));
            }
        })
        .extract(|bus, headers| {
            if bus.read::<IdempotencyCachedResponse>().is_some() {
                headers.insert(
                    "idempotency-replayed",
                    http::HeaderValue::from_static("true"),
                );
            }
        })
        .transform_body(move |bus, head, body| {
            if head.status.is_success()
                && let Some(key) = bus.read::<IdempotencyCacheKey>()
            {
                cache.insert(
                    key.0.clone(),
                    IdempotencyCachedResponse {
                        status: head.status,
                        content_type: head.headers.get(http::header::CONTENT_TYPE).cloned(),
                        body: body.clone(),
                    },
                );
            }
            body
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn auth_bearer_success() {
        let guard = AuthGuard::<String>::bearer(vec!["secret-token".into()]);
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("Bearer secret-token".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        let identity = bus
            .read::<IamIdentity>()
            .expect("identity should be in bus");
        assert_eq!(identity.subject, "bearer-authenticated");
    }

    #[tokio::test]
    async fn auth_bearer_invalid_token() {
        let guard = AuthGuard::<String>::bearer(vec!["secret-token".into()]);
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("Bearer wrong-token".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Fault(ref e) if e.contains("401")));
    }

    #[tokio::test]
    async fn auth_bearer_missing_header() {
        let guard = AuthGuard::<String>::bearer(vec!["token".into()]);
        let mut bus = Bus::new();
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Fault(ref e) if e.contains("401")));
    }

    #[tokio::test]
    async fn auth_apikey_success() {
        let guard = AuthGuard::<String>::api_key("X-Api-Key", vec!["my-api-key".into()]);
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("my-api-key".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
    }

    #[tokio::test]
    async fn auth_apikey_invalid() {
        let guard = AuthGuard::<String>::api_key("X-Api-Key", vec!["valid-key".into()]);
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("invalid-key".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Fault(ref e) if e.contains("401")));
    }

    #[tokio::test]
    async fn auth_custom_validator() {
        let guard = AuthGuard::<String>::custom(|token| {
            if token == "Bearer magic" {
                Ok(IamIdentity::new("custom-user").with_role("admin"))
            } else {
                Err("bad token".into())
            }
        });
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("Bearer magic".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        let id = bus.read::<IamIdentity>().unwrap();
        assert!(id.has_role("admin"));
    }

    #[tokio::test]
    async fn auth_policy_enforcement_role() {
        let guard = AuthGuard::<String>::bearer(vec!["token".into()])
            .with_policy(IamPolicy::RequireRole("admin".into()));
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader("Bearer token".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        // Bearer-authenticated identity has no roles → policy fails
        assert!(matches!(result, Outcome::Fault(ref e) if e.contains("403")));
    }

    #[tokio::test]
    async fn auth_timing_safe_comparison() {
        // Ensure different-length tokens don't short-circuit
        let guard = AuthGuard::<String>::bearer(vec!["short".into()]);
        let mut bus = Bus::new();
        bus.insert(AuthorizationHeader(
            "Bearer a-very-long-different-token".into(),
        ));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Fault(_)));
    }

    #[tokio::test]
    async fn idempotency_no_key_passes_through() {
        let guard = IdempotencyGuard::<String>::ttl_5min();
        let mut bus = Bus::new();
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        assert!(bus.read::<IdempotencyCachedResponse>().is_none());
    }

    #[tokio::test]
    async fn idempotency_cache_miss() {
        let guard = IdempotencyGuard::<String>::ttl_5min();
        let mut bus = Bus::new();
        bus.insert(IdempotencyKey("key-1".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        assert!(bus.read::<IdempotencyCachedResponse>().is_none());
    }

    #[tokio::test]
    async fn idempotency_cache_hit() {
        let guard = IdempotencyGuard::<String>::ttl_5min();
        // Pre-populate cache
        guard
            .cache()
            .insert("key-1".into(), b"cached-body".to_vec());

        let mut bus = Bus::new();
        bus.insert(IdempotencyKey("key-1".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        let cached = bus
            .read::<IdempotencyCachedResponse>()
            .expect("cached response");
        assert_eq!(cached.body.as_ref(), b"cached-body");
    }

    #[tokio::test]
    async fn idempotency_cache_shared_across_clones() {
        let guard1 = IdempotencyGuard::<String>::ttl_5min();
        let guard2 = guard1.clone();
        guard1.cache().insert("shared-key".into(), b"data".to_vec());
        assert!(guard2.cache().get("shared-key").is_some());
        assert_eq!(guard2.max_entries(), IdempotencyCache::DEFAULT_MAX_ENTRIES);
    }

    #[tokio::test]
    async fn idempotency_expired_entry_treated_as_miss() {
        let guard = IdempotencyGuard::<String>::new(std::time::Duration::from_millis(1));
        guard.cache().insert("key-1".into(), b"old".to_vec());
        // Wait for expiry
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;

        let mut bus = Bus::new();
        bus.insert(IdempotencyKey("key-1".into()));
        let result = guard.run("ok".into(), &(), &mut bus).await;
        assert!(matches!(result, Outcome::Next(_)));
        assert!(bus.read::<IdempotencyCachedResponse>().is_none());
        let stats = guard.cache().stats().expect("stats");
        assert_eq!(stats.ttl_pruned, 1);
    }

    #[tokio::test]
    async fn idempotency_cache_evicts_oldest_when_over_capacity() {
        let guard = IdempotencyGuard::<String>::ttl_5min().with_max_entries(2);
        guard.cache().insert("key-1".into(), b"one".to_vec());
        guard.cache().insert("key-2".into(), b"two".to_vec());
        guard.cache().insert("key-3".into(), b"three".to_vec());

        assert_eq!(guard.max_entries(), 2);
        assert!(guard.cache().get("key-1").is_none());
        assert!(guard.cache().get("key-2").is_some());
        assert!(guard.cache().get("key-3").is_some());
        let stats = guard.cache().stats().expect("stats");
        assert_eq!(stats.current_entries, 2);
        assert_eq!(stats.max_entries, 2);
        assert_eq!(stats.capacity_evicted, 1);
    }
}
