//! Bearer token authentication for Inspector production deployments.
//!
//! Enable by calling `Inspector::with_bearer_token("secret-token")`.
//! When enabled, all API requests must include `Authorization: Bearer <token>`.
//! Unauthenticated requests receive 401 Unauthorized.

use axum::http::{HeaderMap, StatusCode};
use serde_json::Value;
use subtle::ConstantTimeEq;

/// Highest role a principal credential may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CredentialRole {
    Viewer,
    Operator,
    Admin,
}

impl CredentialRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "viewer" => Some(Self::Viewer),
            "operator" => Some(Self::Operator),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// A bearer token bound to one principal and its highest role.
#[derive(Clone, serde::Deserialize)]
pub struct PrincipalCredential {
    pub principal: String,
    pub role: CredentialRole,
    /// An agent's write actions always wait for a person's approval, and an
    /// agent cannot approve (`"agent": true` in the credential file).
    #[serde(default)]
    pub agent: bool,
    token: String,
}

impl PrincipalCredential {
    pub fn new(
        principal: impl Into<String>,
        role: CredentialRole,
        token: impl Into<String>,
    ) -> Self {
        Self {
            principal: principal.into(),
            role,
            agent: false,
            token: token.into(),
        }
    }

    /// An agent credential with the `operator` role.
    pub fn agent(principal: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            agent: true,
            ..Self::new(principal, CredentialRole::Operator, token)
        }
    }
}

impl std::fmt::Debug for PrincipalCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrincipalCredential")
            .field("principal", &self.principal)
            .field("role", &self.role)
            .field("agent", &self.agent)
            .finish_non_exhaustive()
    }
}

/// Who a request authenticated as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authenticated {
    /// No bearer authentication is configured.
    Anonymous,
    /// The shared token (`with_bearer_token`): every holder can claim any role.
    SharedToken,
    /// A principal credential; `role` is the highest role the request may use.
    Principal {
        principal: String,
        role: CredentialRole,
        agent: bool,
    },
}

/// Bearer token authentication configuration.
#[derive(Clone, Debug, Default)]
pub struct BearerAuth {
    /// The expected bearer token. If None, bearer auth is disabled.
    pub token: Option<String>,
    /// Principal credentials (`with_principal_credential`). A matching token
    /// binds the request to that principal, and its `X-Ranvier-Role` may not
    /// exceed the credential's role.
    pub principals: Vec<PrincipalCredential>,
    /// Production (0.54): the shared token is refused; only principal
    /// credentials authenticate. Set by the Inspector from its profile.
    pub(crate) refuse_shared_token: bool,
}

impl BearerAuth {
    /// Create a new BearerAuth from environment variable `RANVIER_INSPECTOR_TOKEN`,
    /// plus principal credentials from the JSON file named by
    /// `RANVIER_INSPECTOR_PRINCIPALS_FILE` (`[{"principal", "role", "token"}]`).
    pub fn from_env() -> Self {
        let principals = std::env::var("RANVIER_INSPECTOR_PRINCIPALS_FILE")
            .ok()
            .map(|path| match load_principals(&path) {
                Ok(principals) => principals,
                Err(reason) => {
                    // Fail closed: an unreadable credential file enables
                    // authentication with no accepted token.
                    tracing::error!(reason = %reason, "Inspector principal credential file rejected");
                    vec![PrincipalCredential::new(
                        "",
                        CredentialRole::Viewer,
                        unusable_token(),
                    )]
                }
            })
            .unwrap_or_default();
        Self {
            token: normalize_token(std::env::var("RANVIER_INSPECTOR_TOKEN").ok()),
            principals,
            refuse_shared_token: false,
        }
    }

    /// Check if bearer auth is enabled.
    pub fn is_enabled(&self) -> bool {
        self.expected_token().is_some() || !self.principals.is_empty()
    }

    /// Authenticate the request's bearer token. Principal credentials are
    /// checked first (every one, in constant time), then the shared token.
    pub fn authenticate(
        &self,
        headers: &HeaderMap,
    ) -> Result<Authenticated, (StatusCode, axum::Json<Value>)> {
        if !self.is_enabled() {
            return Ok(Authenticated::Anonymous);
        }
        let Some(token) = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(|v| v.trim().as_bytes())
        else {
            return Err(missing_token());
        };
        let mut matched: Option<&PrincipalCredential> = None;
        for credential in &self.principals {
            let expected = credential.token.as_bytes();
            let equal: bool = (token.len() == expected.len() && token.ct_eq(expected).into())
                && !credential.token.is_empty();
            if equal && matched.is_none() {
                matched = Some(credential);
            }
        }
        if let Some(credential) = matched {
            return Ok(Authenticated::Principal {
                principal: credential.principal.clone(),
                role: credential.role,
                agent: credential.agent,
            });
        }
        if let Some(expected) = self.expected_token() {
            let expected = expected.as_bytes();
            if token.len() == expected.len() && token.ct_eq(expected).into() {
                if self.refuse_shared_token {
                    return Err((
                        StatusCode::UNAUTHORIZED,
                        axum::Json(serde_json::json!({
                            "error": "shared_token_refused",
                            "message": "the shared bearer token is refused in production; use a principal credential"
                        })),
                    ));
                }
                return Ok(Authenticated::SharedToken);
            }
        }
        Err(invalid_token())
    }

    /// The role a principal request may use: the `X-Ranvier-Role` it sent, if
    /// that does not exceed its credential, otherwise its credential's role.
    /// A claim above the credential is refused (403).
    pub fn bound_role(
        claimed: Option<&str>,
        credential: CredentialRole,
    ) -> Result<CredentialRole, (StatusCode, axum::Json<Value>)> {
        match claimed {
            None => Ok(credential),
            Some(value) => match CredentialRole::parse(value) {
                Some(role) if role <= credential => Ok(role),
                Some(_) => Err((
                    StatusCode::FORBIDDEN,
                    axum::Json(serde_json::json!({
                        "error": "role_exceeds_credential",
                        "message": "X-Ranvier-Role is higher than this credential allows"
                    })),
                )),
                None => Err((
                    StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({ "error": "invalid_x_ranvier_role" })),
                )),
            },
        }
    }

    /// Validate the Authorization header against the configured token.
    /// Returns Ok(()) if auth passes, Err with status code and error body if not.
    pub fn validate(&self, headers: &HeaderMap) -> Result<(), (StatusCode, axum::Json<Value>)> {
        if !self.principals.is_empty() || self.refuse_shared_token {
            return self.authenticate(headers).map(|_| ());
        }
        let Some(expected) = self.expected_token() else {
            return Ok(()); // Auth not enabled
        };

        let auth_header = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");

        if let Some(token) = auth_header.strip_prefix("Bearer ") {
            let provided = token.trim().as_bytes();
            let expected_bytes = expected.as_bytes();
            // Use constant-time comparison to prevent timing attacks.
            if provided.len() == expected_bytes.len() && provided.ct_eq(expected_bytes).into() {
                return Ok(());
            }
            return Err((
                StatusCode::UNAUTHORIZED,
                axum::Json(serde_json::json!({
                    "error": "invalid_bearer_token",
                    "message": "The provided bearer token is invalid"
                })),
            ));
        }

        Err((
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "error": "missing_bearer_token",
                "message": "Authorization: Bearer <token> header is required"
            })),
        ))
    }

    fn expected_token(&self) -> Option<&str> {
        self.token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
    }
}

fn missing_token() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({
            "error": "missing_bearer_token",
            "message": "Authorization: Bearer <token> header is required"
        })),
    )
}

fn invalid_token() -> (StatusCode, axum::Json<Value>) {
    (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({
            "error": "invalid_bearer_token",
            "message": "The provided bearer token is invalid"
        })),
    )
}

/// Reads `[{"principal", "role", "token"}]`. Principals and tokens must be
/// non-empty and unique; tokens shorter than 16 bytes are refused.
fn load_principals(path: &str) -> Result<Vec<PrincipalCredential>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read: {e}"))?;
    let principals: Vec<PrincipalCredential> =
        serde_json::from_str(&text).map_err(|e| format!("invalid JSON: {e}"))?;
    validate_principals(&principals)?;
    Ok(principals)
}

pub(crate) fn validate_principals(principals: &[PrincipalCredential]) -> Result<(), String> {
    let mut names = std::collections::HashSet::new();
    let mut tokens = std::collections::HashSet::new();
    for credential in principals {
        if credential.principal.trim().is_empty() {
            return Err("empty principal".into());
        }
        if credential.token.trim().len() < 16 {
            return Err(format!(
                "token of {} is shorter than 16 bytes",
                credential.principal
            ));
        }
        if !names.insert(credential.principal.as_str()) {
            return Err(format!("duplicate principal {}", credential.principal));
        }
        if !tokens.insert(credential.token.as_str()) {
            return Err("two principals share a token".into());
        }
    }
    Ok(())
}

/// A token no client can present (it contains a NUL byte).
fn unusable_token() -> String {
    "\0unusable-credential".into()
}

pub(crate) fn normalize_token(token: Option<String>) -> Option<String> {
    token
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}
