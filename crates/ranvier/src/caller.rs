//! Who starts an execution and who asks something of it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// Who starts an execution or asks something of it, as the caller of the
/// library has authenticated them. It is written to the journal: never put a
/// token into it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Caller {
    /// The name of the person or the program. The same person must have the
    /// same name wherever they come from. Names that start with `ranvier:`
    /// belong to the library.
    pub subject: String,
    /// The tenant the caller belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    /// The roles at the time of the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// Anything else a decision needs, such as a department.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub claims: BTreeMap<String, Value>,
    /// Whether this is an automated tool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    via: Option<String>,
    /// Whether they may approve although somebody acts for them. This is a
    /// permission, and not a part of who it is: it is never written.
    #[serde(skip)]
    approves: bool,
}

impl Caller {
    /// A caller with this name and nothing else.
    pub fn new(subject: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            tenant: None,
            roles: Vec::new(),
            claims: BTreeMap::new(),
            agent: false,
            via: None,
            approves: false,
        }
    }

    /// The caller that this one acts for: a web application does what the person
    /// in front of it asks for, with its own credential. `self` is that
    /// credential, `scope` is what it may do, and the rest is what the request
    /// says about the person.
    ///
    /// The result has the roles that are asked for and that the scope has, no
    /// claims, and is an automated tool if the credential is one. A credential
    /// of a tenant acts within that tenant only, whatever the scope says.
    ///
    /// # Errors
    ///
    /// See [`DelegationError`].
    pub fn acting_for(
        &self,
        scope: &Delegation,
        subject: impl Into<String>,
        tenant: Option<&str>,
        roles: &[String],
    ) -> Result<Self, DelegationError> {
        let subject = subject.into();
        if self.via.is_some() {
            return Err(DelegationError::Twice);
        }
        if subject.is_empty() || subject.starts_with("ranvier:") {
            return Err(DelegationError::Subject);
        }
        let tenant = tenant.or(self.tenant.as_deref());
        let is_own = self.tenant.is_none() || self.tenant.as_deref() == tenant;
        let is_in_scope = match (&scope.tenants, tenant) {
            (None, _) => true,
            (Some(tenants), Some(tenant)) => tenants.iter().any(|own| own == tenant),
            (Some(_), None) => false,
        };
        if !is_own || !is_in_scope {
            return Err(DelegationError::Tenant);
        }
        let roles = roles.iter().filter(|role| scope.roles.contains(role));
        Ok(Self {
            tenant: tenant.map(ToOwned::to_owned),
            roles: roles.cloned().collect(),
            agent: self.agent,
            via: Some(self.subject.clone()),
            approves: scope.approves,
            ..Self::new(subject)
        })
    }

    /// Whoever did something, as far as that is written.
    pub(crate) fn of(actor: Actor) -> Self {
        Self {
            agent: actor.agent,
            via: actor.via,
            ..Self::new(actor.subject)
        }
    }

    /// The credential that acts for this caller.
    pub fn via(&self) -> Option<&str> {
        self.via.as_deref()
    }

    /// Whether this caller can approve what somebody else proposed. The same
    /// person cannot, whatever credential they come with, and neither can
    /// whoever acts for the other one.
    pub(crate) fn may_approve(&self, proposer: &Actor) -> bool {
        !self.agent
            && (self.via.is_none() || self.approves)
            && self.subject != proposer.subject
            && proposer.via.as_ref() != Some(&self.subject)
            && self.via.as_ref() != Some(&proposer.subject)
    }

    /// The caller as it is written next to what they did.
    pub fn actor(&self) -> Actor {
        Actor {
            subject: self.subject.clone(),
            via: self.via.clone(),
            agent: self.agent,
        }
    }
}

/// What a credential may do in the name of others, see
/// [`Caller::acting_for`]. It belongs to the credential, where the application
/// keeps it, and never comes with a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delegation {
    tenants: Option<Vec<String>>,
    roles: Vec<String>,
    approves: bool,
}

impl Delegation {
    /// For people of these tenants.
    pub fn in_tenants(tenants: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            tenants: Some(tenants.into_iter().map(Into::into).collect()),
            ..Self::default()
        }
    }

    /// For people of every tenant, and for those who have none and see all.
    pub fn everywhere() -> Self {
        Self::default()
    }

    /// The roles that a request can ask for. Without this there are none.
    #[must_use]
    pub fn roles(self, roles: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            roles: roles.into_iter().map(Into::into).collect(),
            ..self
        }
    }

    /// Lets them also approve what somebody else has proposed.
    ///
    /// Whoever has this credential can name two people, so that nothing but the
    /// login in front of it makes sure that two people have agreed. Without
    /// this, whoever approves comes with a credential of their own.
    #[must_use]
    pub fn approvals(self) -> Self {
        Self {
            approves: true,
            ..self
        }
    }

    /// Whether [`approvals`](Self::approvals) was said.
    pub fn may_approve(&self) -> bool {
        self.approves
    }
}

/// Why a credential cannot act for somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DelegationError {
    /// Somebody acts for this caller already.
    Twice,
    /// It has no name, or one that belongs to the library.
    Subject,
    /// The credential does not reach this tenant, or not all tenants.
    Tenant,
}

impl fmt::Display for DelegationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Twice => "somebody acts for this caller already",
            Self::Subject => "this name cannot be acted for",
            Self::Tenant => "the credential does not reach this tenant",
        })
    }
}

impl std::error::Error for DelegationError {}

/// Who did something. What the library does itself is done by names that start
/// with `ranvier:`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Actor {
    /// The name of the person or the program.
    pub subject: String,
    /// The credential that acted for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Whether this is an automated tool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
}

impl Actor {
    /// The library itself: `ranvier:` and the part of it that acted.
    pub(crate) fn library(part: &str) -> Self {
        Self {
            subject: format!("ranvier:{part}"),
            via: None,
            agent: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_acts_for_a_caller_is_written_next_to_what_they_did() {
        let text = r#"{"subject":"kim","agent":true,"via":"desk"}"#;
        let caller: Caller = serde_json::from_str(text).unwrap();
        assert_eq!(caller.via(), Some("desk"));
        assert_eq!(serde_json::to_string(&caller.actor()).unwrap(), {
            r#"{"subject":"kim","via":"desk","agent":true}"#
        });
        assert_eq!(Caller::new("kim").via(), None);
    }

    #[test]
    fn ops_003_who_approves() {
        let caller = |text: &str| {
            let mut caller = serde_json::from_str::<Caller>(text).unwrap();
            caller.approves = true;
            caller
        };
        let kim = caller(r#"{"subject":"kim"}"#);
        let kim_at_the_desk = caller(r#"{"subject":"kim","via":"desk"}"#);
        let lee_for_kim = caller(r#"{"subject":"lee","via":"kim"}"#);
        let lee = caller(r#"{"subject":"lee"}"#);
        assert!(lee.may_approve(&kim.actor()) && kim_at_the_desk.may_approve(&lee.actor()));
        let lee_at_the_desk = caller(r#"{"subject":"lee","via":"desk"}"#);
        assert!(lee_at_the_desk.may_approve(&kim_at_the_desk.actor()));
        assert!(!kim_at_the_desk.may_approve(&kim.actor()));
        assert!(!lee_for_kim.may_approve(&kim.actor()));
        assert!(!kim.may_approve(&lee_for_kim.actor()));
    }

    #[test]
    fn sta_008_a_credential_acts_for_people() {
        let mut desk = Caller::new("desk");
        desk.roles = vec!["admin".into()];
        desk.claims.insert("floor".into(), 3.into());
        let roles = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let scope = Delegation::in_tenants(["red", "blue"]).roles(["clerk", "manager"]);
        let asked = roles(&["clerk", "admin"]);
        let kim = desk.acting_for(&scope, "kim", Some("red"), &asked).unwrap();
        assert_eq!((&*kim.subject, kim.via()), ("kim", Some("desk")));
        assert_eq!(kim.tenant.as_deref(), Some("red"));
        assert_eq!(kim.roles, roles(&["clerk"]), "not that of the credential");
        assert!(kim.claims.is_empty() && !kim.agent);

        use DelegationError::{Subject, Tenant, Twice};
        let everywhere = Delegation::everywhere();
        assert_eq!(kim.acting_for(&everywhere, "lee", None, &[]), Err(Twice));
        for (scope, subject, tenant, why) in [
            (&scope, "kim", Some("green"), Tenant),
            // One who sees all tenants.
            (&scope, "kim", None, Tenant),
            (&everywhere, "", None, Subject),
            (&everywhere, "ranvier:system", None, Subject),
        ] {
            assert_eq!(desk.acting_for(scope, subject, tenant, &[]), Err(why));
        }
        let all = desk.acting_for(&everywhere, "kim", None, &asked).unwrap();
        assert_eq!((all.tenant, all.roles), (None, roles(&[])));

        // The credential itself belongs to a tenant.
        desk.tenant = Some("red".into());
        desk.agent = true;
        let green = desk.acting_for(&everywhere, "kim", Some("green"), &[]);
        assert_eq!(green, Err(Tenant));
        let own = desk.acting_for(&everywhere, "kim", None, &[]).unwrap();
        assert_eq!((own.tenant.as_deref(), own.agent), (Some("red"), true));
        let blue = Delegation::in_tenants(["blue"]);
        assert_eq!(desk.acting_for(&blue, "kim", None, &[]), Err(Tenant));
    }

    #[test]
    fn ops_008_a_credential_that_may_not_approve() {
        let desk = Caller::new("desk");
        let of = |scope: &Delegation, name: &str| desk.acting_for(scope, name, None, &[]).unwrap();
        let (without, with) = (
            Delegation::everywhere(),
            Delegation::everywhere().approvals(),
        );
        let kim = of(&without, "kim").actor();
        assert!(!of(&without, "lee").may_approve(&kim));
        assert!(of(&with, "lee").may_approve(&kim));
        assert!(!of(&with, "kim").may_approve(&kim));
        assert!(Caller::new("lee").may_approve(&kim));
        assert!(
            !serde_json::to_string(&of(&with, "lee"))
                .unwrap()
                .contains("approves")
        );
    }
}
