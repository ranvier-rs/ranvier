//! Who starts an execution and who asks something of it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
        let caller = |text: &str| serde_json::from_str::<Caller>(text).unwrap();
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
}
