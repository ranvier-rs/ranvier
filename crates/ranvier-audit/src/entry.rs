//! What is written, and how it reads.

use ranvier::{Actor, Caller};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::Row;
use sqlx::postgres::PgRow;

/// What somebody did, or wanted to do.
///
/// ```
/// use ranvier::Caller;
/// use ranvier_audit::Entry;
///
/// let kim = Caller::new("kim");
/// let entry = Entry::new(&kim, "user.role.grant")
///     .on("user/lee")
///     .because("on call this week")
///     .detail(serde_json::json!({"role": "operator"}));
/// ```
///
/// It is kept for years and can be changed by nobody. Never put a password, a token or
/// anything into it that a person may ask you to forget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[must_use]
pub struct Entry {
    what: String,
    target: Option<String>,
    by: Actor,
    tenant: Option<String>,
    reason: Option<String>,
    outcome: Option<String>,
    request: Option<String>,
    detail: Option<Value>,
}

impl Entry {
    /// What it was, in words that do not change, such as `login`, and who did it, as the
    /// application has authenticated them.
    pub fn new(by: &Caller, what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            target: None,
            by: by.actor(),
            tenant: by.tenant.clone(),
            reason: None,
            outcome: None,
            request: None,
            detail: None,
        }
    }

    /// What it was done to, such as `order/7`.
    pub fn on(self, target: impl Into<String>) -> Self {
        Self {
            target: Some(target.into()),
            ..self
        }
    }

    /// The tenant it is about, if that is not the one of whoever did it.
    pub fn tenant(self, tenant: impl Into<String>) -> Self {
        Self {
            tenant: Some(tenant.into()),
            ..self
        }
    }

    /// Why they did it, in their words.
    pub fn because(self, reason: impl Into<String>) -> Self {
        Self {
            reason: Some(reason.into()),
            ..self
        }
    }

    /// What came of it, such as `refused`.
    pub fn outcome(self, outcome: impl Into<String>) -> Self {
        Self {
            outcome: Some(outcome.into()),
            ..self
        }
    }

    /// The request it belongs to. Entries with the same one belong together.
    pub fn request(self, request: impl Into<String>) -> Self {
        Self {
            request: Some(request.into()),
            ..self
        }
    }

    /// Anything else that somebody has to know later.
    pub fn detail(self, detail: impl Into<Value>) -> Self {
        Self {
            detail: Some(detail.into()),
            ..self
        }
    }
}

/// An entry as it is in the table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Recorded {
    /// Its number. One that is missing is a transaction that was rolled back, or an entry
    /// that was deleted before it was sealed.
    pub id: i64,
    /// When it was written, in microseconds since 1970.
    pub at: i64,
    /// What somebody did.
    pub what: String,
    /// What it was done to.
    pub target: Option<String>,
    /// Who did it.
    pub subject: String,
    /// The credential that acted for them.
    pub via: Option<String>,
    /// Whether that is an automated tool.
    pub agent: bool,
    /// The tenant it is about.
    pub tenant: Option<String>,
    /// Why they did it.
    pub reason: Option<String>,
    /// What came of it.
    pub outcome: Option<String>,
    /// The request it belongs to.
    pub request: Option<String>,
    /// Anything else, as the JSON it was written as.
    pub detail: Option<String>,
    /// The number of the seal it is under. Nothing if there is none yet.
    pub seal: Option<i64>,
}

/// What [`Recorded`] is read from.
pub(crate) const COLUMNS: &str = "id, (extract(epoch FROM at) * 1000000)::int8, what, target, \
     subject, via, agent, tenant, reason, outcome, request, detail, seal";

impl Recorded {
    pub(crate) fn read(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get(0)?,
            at: row.try_get(1)?,
            what: row.try_get(2)?,
            target: row.try_get(3)?,
            subject: row.try_get(4)?,
            via: row.try_get(5)?,
            agent: row.try_get(6)?,
            tenant: row.try_get(7)?,
            reason: row.try_get(8)?,
            outcome: row.try_get(9)?,
            request: row.try_get(10)?,
            detail: row.try_get(11)?,
            seal: row.try_get(12)?,
        })
    }

    /// Everything that is sealed, in a form that is the same for ever.
    pub(crate) fn form(&self) -> Vec<u8> {
        let all = (
            (self.id, self.at),
            (&self.what, &self.target),
            (&self.subject, &self.via, self.agent),
            (&self.tenant, &self.reason, &self.outcome),
            (&self.request, &self.detail),
        );
        serde_json::to_vec(&all).expect("texts and numbers are JSON")
    }
}

impl Entry {
    /// For the parameters of `INSERT`, in the order of the columns.
    pub(crate) fn into_parts(self) -> ([Option<String>; 9], bool) {
        let detail = self.detail.map(|detail| detail.to_string());
        let texts = [
            Some(self.what),
            self.target,
            Some(self.by.subject),
            self.by.via,
            self.tenant,
            self.reason,
            self.outcome,
            self.request,
            detail,
        ];
        (texts, self.by.agent)
    }
}
