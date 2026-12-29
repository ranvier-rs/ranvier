//! Who may use the API.

use ranvier::{Caller, Delegation};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;

/// A token shorter than this could be guessed.
const SHORTEST: usize = 32;

/// A token, and who comes with it.
///
/// Everybody sees how the executions of their tenant stand. Only who has the role
/// `operator` changes anything, and sees the value that a proposal would write.
#[must_use]
#[derive(Clone)]
pub struct Credential {
    token: [u8; 32],
    fault: Option<&'static str>,
    pub(crate) caller: Caller,
    is_for_all: bool,
    pub(crate) acts: Option<Delegation>,
}

impl Credential {
    /// Whoever sends this token is this caller. Only a hash of it is kept.
    pub fn new(token: &str, caller: Caller) -> Self {
        let is_strange = token.contains(|letter: char| !letter.is_ascii_graphic());
        let fault = match () {
            () if token.len() < SHORTEST => Some("a token has fewer than 32 characters"),
            () if is_strange => Some("a token has a character that a header cannot have"),
            () if caller.subject.is_empty() => Some("a credential has no subject"),
            () if caller.subject.starts_with("ranvier:") => {
                Some("a subject that starts with `ranvier:` belongs to the library")
            }
            () => None,
        };
        Self {
            token: Sha256::digest(token).into(),
            fault,
            caller,
            is_for_all: false,
            acts: None,
        }
    }

    /// The caller has no tenant, and sees and changes the executions of all of them. It is
    /// an error if neither this nor a tenant is there.
    pub fn all_tenants(self) -> Self {
        Self {
            is_for_all: true,
            ..self
        }
    }

    /// Lets it act for other people, as an application does that they log in to. It says for
    /// whom with every request, see the crate's guide, and gets no further than `scope`.
    pub fn acts_for(self, scope: Delegation) -> Self {
        Self {
            acts: Some(scope),
            ..self
        }
    }

    fn fault(&self) -> Option<&'static str> {
        let has_tenant = self.caller.tenant.is_some();
        self.fault.or(match has_tenant == self.is_for_all {
            true if has_tenant => Some("a credential has a tenant and is for all of them"),
            true => Some("a credential has no tenant, and does not say that it is for all"),
            false => None,
        })
    }
}

/// The token is not in it, and not its hash either.
impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("caller", &self.caller)
            .field("acts", &self.acts)
            .finish_non_exhaustive()
    }
}

/// Everybody who may use the API.
///
/// Each person and each program has a credential of its own, because the journals say who
/// has decided something. There is no token for several people, and nothing works without
/// one: not on the computer of a developer either, where every page in the browser reaches
/// it.
#[derive(Clone, Debug)]
pub struct Credentials(HashMap<[u8; 32], Credential>);

impl Credentials {
    /// These ones. One person can have two of them, while an old token is replaced.
    ///
    /// # Errors
    ///
    /// If there is none, two have the same token, a token has fewer than 32 characters, or it
    /// does not say whether it is for a tenant or for all of them.
    pub fn new(all: impl IntoIterator<Item = Credential>) -> Result<Self, CredentialsError> {
        let mut known = HashMap::new();
        for credential in all {
            if let Some(fault) = credential.fault() {
                return Err(CredentialsError::of(&credential, fault));
            }
            if let Some(other) = known.insert(credential.token, credential) {
                let fault = "two credentials have the same token";
                return Err(CredentialsError::of(&other, fault));
            }
        }
        if known.is_empty() {
            return Err(CredentialsError("there is no credential".to_owned()));
        }
        Ok(Self(known))
    }

    /// Those of a file, which the application has read. It is a list in JSON:
    ///
    /// ```
    /// # let read = ranvier_inspector::Credentials::read(r#"
    /// [
    ///   {
    ///     "token": "a-long-random-text-that-nobody-guesses",
    ///     "subject": "kim",
    ///     "tenant": "acme",
    ///     "roles": ["operator"]
    ///   },
    ///   {
    ///     "token": "another-text-as-long-and-as-random",
    ///     "subject": "studio",
    ///     "all_tenants": true,
    ///     "acts_for": { "tenants": ["acme"], "roles": ["operator"], "approvals": false }
    ///   }
    /// ]
    /// # "#);
    /// # assert!(read.is_ok(), "{read:?}");
    /// ```
    ///
    /// Instead of `tenants`, `acts_for` can have `all_tenants` too. An automated tool has
    /// `"agent": true`: it proposes, and never decides.
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new), or if it is not such a list. No token is in the error.
    pub fn read(json: &str) -> Result<Self, CredentialsError> {
        let all: Vec<Written> = serde_json::from_str(json).map_err(|error| {
            // What it says itself could have a part of a token in it.
            let (line, column) = (error.line(), error.column());
            let known = "token, subject, tenant or all_tenants, roles, agent and acts_for";
            CredentialsError(format!(
                "line {line}, column {column}: a credential has nothing but {known}"
            ))
        })?;
        let all: Result<Vec<_>, _> = all.into_iter().map(Credential::try_from).collect();
        Self::new(all?)
    }

    pub(crate) fn of(&self, token: &str) -> Option<&Credential> {
        let hash: [u8; 32] = Sha256::digest(token).into();
        self.0.get(&hash)
    }

    pub(crate) fn approve_for_others(&self) -> bool {
        let mut scopes = self.0.values().filter_map(|it| it.acts.as_ref());
        scopes.any(Delegation::may_approve)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    token: String,
    subject: String,
    tenant: Option<String>,
    #[serde(default)]
    all_tenants: bool,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    agent: bool,
    acts_for: Option<Scope>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    tenants: Option<Vec<String>>,
    #[serde(default)]
    all_tenants: bool,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    approvals: bool,
}

impl TryFrom<Written> for Credential {
    type Error = CredentialsError;

    fn try_from(written: Written) -> Result<Self, CredentialsError> {
        let mut caller = Caller::new(written.subject);
        caller.tenant = written.tenant;
        caller.roles = written.roles;
        caller.agent = written.agent;
        let mut credential = Self::new(&written.token, caller);
        credential.is_for_all = written.all_tenants;
        let Some(scope) = written.acts_for else {
            return Ok(credential);
        };
        let acts = match (scope.tenants, scope.all_tenants) {
            (Some(tenants), false) => Delegation::in_tenants(tenants),
            (None, true) => Delegation::everywhere(),
            _ => {
                let fault = "`acts_for` needs either `tenants` or `all_tenants`";
                return Err(CredentialsError::of(&credential, fault));
            }
        };
        let acts = acts.roles(scope.roles);
        Ok(credential.acts_for(if scope.approvals {
            acts.approvals()
        } else {
            acts
        }))
    }
}

/// Why nobody could use the API, or somebody who should not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialsError(String);

impl CredentialsError {
    fn of(credential: &Credential, fault: &str) -> Self {
        Self(format!("{:?}: {fault}", credential.caller.subject))
    }
}

impl fmt::Display for CredentialsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the credentials cannot be used: {}", self.0)
    }
}

impl std::error::Error for CredentialsError {}
