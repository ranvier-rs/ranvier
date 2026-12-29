//! What the Inspector says, as far as people look at it here. It may say more than that.

use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::fmt;

/// A text that somebody else has written: a step, a person, a client of the service. What
/// would move the cursor or turn the direction of the line around is written out.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Text(String);

impl Text {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        let deceives = |c: char| {
            c.is_control()
                || matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        };
        if !text.contains(deceives) {
            return Self(text);
        }
        let mut clean = String::new();
        for c in text.chars() {
            if deceives(c) {
                clean.extend(c.escape_default());
            } else {
                clean.push(c);
            }
        }
        Self(clean)
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(&self.0)
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct About {
    pub(crate) name: Text,
    #[serde(default)]
    pub(crate) version: Text,
    #[serde(default)]
    pub(crate) apis: Vec<Text>,
    #[serde(default)]
    pub(crate) you: You,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct You {
    pub(crate) subject: Text,
    pub(crate) agent: bool,
    pub(crate) tenant: Option<Text>,
    pub(crate) roles: Vec<Text>,
}

impl You {
    pub(crate) fn is_operator(&self) -> bool {
        self.roles.iter().any(|role| role.as_str() == "operator")
    }
}

#[derive(Deserialize)]
pub(crate) struct Page<T> {
    pub(crate) items: Vec<T>,
    pub(crate) next: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Actor {
    subject: Text,
    via: Option<Text>,
    agent: bool,
}

impl fmt::Display for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            subject,
            via,
            agent,
        } = self;
        f.write_str(subject.as_str())?;
        if let Some(via) = via {
            write!(f, " (via {via})")?;
        }
        if *agent {
            f.write_str(" (automated)")?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub(crate) struct Execution {
    pub(crate) id: Text,
    pub(crate) workflow: Text,
    pub(crate) state: Text,
    pub(crate) step: Option<Text>,
    pub(crate) reason: Option<Text>,
    pub(crate) caller: Actor,
    pub(crate) tenant: Option<Text>,
    pub(crate) parent: Option<Text>,
    pub(crate) revision: u64,
    pub(crate) started_at: Text,
    pub(crate) updated_at: Text,
}

#[derive(Deserialize)]
pub(crate) struct Explanation {
    pub(crate) execution: Execution,
    pub(crate) steps: Vec<Step>,
    pub(crate) offers: Vec<Offer>,
    pub(crate) awaited: Vec<Awaited>,
    pub(crate) proposal: Option<Proposal>,
    pub(crate) unread: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Step {
    pub(crate) step: Text,
    pub(crate) state: Text,
    pub(crate) reason: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Offer {
    pub(crate) action: Text,
    pub(crate) step: Option<Text>,
    pub(crate) reason: Option<Text>,
    pub(crate) undo: bool,
    pub(crate) idempotency_key: Option<Text>,
    pub(crate) needs_approval: bool,
    pub(crate) leads_to: Option<Prospect>,
}

#[derive(Deserialize)]
pub(crate) struct Prospect {
    pub(crate) state: Text,
    pub(crate) step: Option<Text>,
    pub(crate) undoes: Vec<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Awaited {
    pub(crate) step: Text,
    pub(crate) what: Text,
    pub(crate) until: Option<Text>,
    pub(crate) execution: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Proposal {
    pub(crate) action: Value,
    pub(crate) by: Actor,
    pub(crate) reason: Text,
    pub(crate) hides_value: bool,
}

#[derive(Deserialize)]
pub(crate) struct Acted {
    pub(crate) outcome: Text,
    pub(crate) revision: u64,
}

#[derive(Deserialize)]
pub(crate) struct Event {
    pub(crate) at: Text,
    pub(crate) what: Text,
    pub(crate) detail: Option<Text>,
    pub(crate) step: Option<Text>,
    pub(crate) attempt: Option<u32>,
    pub(crate) undo: bool,
    pub(crate) reason: Option<Text>,
    pub(crate) by: Option<Actor>,
    pub(crate) approved_by: Option<Actor>,
    pub(crate) execution: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Store {
    pub(crate) mode: Text,
    pub(crate) by: Option<Actor>,
    pub(crate) reason: Option<Text>,
    pub(crate) at: Option<Text>,
    pub(crate) requires_encryption: bool,
    pub(crate) is_done: bool,
}

#[derive(Deserialize)]
pub(crate) struct Schedule {
    pub(crate) name: Text,
    pub(crate) workflow: Text,
    pub(crate) cron: Text,
    pub(crate) zone: Text,
    pub(crate) next: Option<Text>,
    pub(crate) last: Option<Text>,
    pub(crate) is_running: bool,
    pub(crate) has_runner: bool,
    pub(crate) is_held: bool,
    pub(crate) by: Option<Actor>,
    pub(crate) reason: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Runner {
    pub(crate) name: Text,
    pub(crate) seen_at: Text,
    pub(crate) workflows: Vec<Known>,
}

#[derive(Deserialize)]
pub(crate) struct Known {
    pub(crate) workflow: Text,
    pub(crate) version: Text,
    pub(crate) fingerprint: Text,
}

#[derive(Deserialize)]
pub(crate) struct AuditEntry {
    pub(crate) at: Text,
    pub(crate) what: Text,
    pub(crate) target: Option<Text>,
    pub(crate) by: Actor,
    pub(crate) reason: Option<Text>,
    pub(crate) outcome: Option<Text>,
}

#[derive(Deserialize)]
pub(crate) struct AuditCheck {
    pub(crate) entries: i64,
    #[serde(default)]
    pub(crate) archived_to: Option<i64>,
    pub(crate) open: i64,
    pub(crate) open_since: Option<Text>,
    pub(crate) broken: Vec<Text>,
}

#[derive(Deserialize)]
pub(crate) struct Check {
    pub(crate) fit: usize,
    pub(crate) unfit: Vec<Unfit>,
}

#[derive(Deserialize)]
pub(crate) struct Unfit {
    pub(crate) execution: Text,
    pub(crate) workflow: Text,
    pub(crate) step: Option<Text>,
    pub(crate) reason: Text,
}
