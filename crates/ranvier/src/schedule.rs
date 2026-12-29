//! What a store knows of schedules, and what a person can do with them. When
//! one is due is decided where its rule is, see `cron.rs`.

use crate::caller::Actor;
use crate::client::Client;
use crate::flow::cut;
use crate::machine::record::Time;
use crate::operate::ActError;
use crate::runner::DEAD_AFTER;
use crate::store::{Store, StoreError};
use serde::{Deserialize, Serialize};

/// What happens at a time when the execution of the time before has not ended.
/// One that waits for a person has not ended either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Overlap {
    /// Nothing. The store counts how often that was.
    #[default]
    Skip,
    /// Another one starts beside it.
    Start,
}

/// What happens to the times that were missed because no runner was there, or
/// the store took nothing new.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Missed {
    /// The last of them is made up for, as soon as that is possible.
    #[default]
    Last,
    /// Nothing, if it is more than a minute ago. The next one is the next time.
    Skip,
}

/// When something is to be started, as the store keeps it. The fingerprint is
/// made of its text: what is added later is not written if it says nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Rule {
    pub(crate) cron: String,
    pub(crate) zone: String,
    #[serde(default)]
    pub(crate) overlap: Overlap,
    #[serde(default)]
    pub(crate) missed: Missed,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tenant: Option<String>,
}

/// A schedule as it is stored.
#[derive(Clone, Debug)]
pub struct Entry {
    pub(crate) name: String,
    pub(crate) workflow: String,
    pub(crate) rule: Rule,
    pub(crate) fingerprint: String,
    /// Nothing if a runner has to find out.
    pub(crate) next: Option<Time>,
    pub(crate) held: bool,
    pub(crate) by: Option<Actor>,
    pub(crate) reason: Option<String>,
    /// The execution that was started last.
    pub(crate) last: Option<String>,
    pub(crate) skipped: u64,
    /// A living runner has this rule.
    pub(crate) has_runner: bool,
    /// The last execution has not ended.
    pub(crate) is_running: bool,
}

/// A new state of a schedule. If it is not as it was, or somebody holds it,
/// nothing happens.
#[derive(Clone, Debug)]
pub struct Advance {
    pub(crate) name: String,
    pub(crate) workflow: String,
    pub(crate) rule: Rule,
    pub(crate) fingerprint: String,
    /// The fingerprint and the time it had. Without them it is a new one.
    pub(crate) before: Option<(String, Option<Time>)>,
    pub(crate) next: Time,
    /// What was started for the time before, if anything was.
    pub(crate) last: Option<String>,
    pub(crate) skips: bool,
}

/// A schedule, and how it stands.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Scheduled {
    /// Its name.
    pub name: String,
    /// The workflow it starts.
    pub workflow: String,
    /// The tenant it starts it in.
    pub tenant: Option<String>,
    /// The times, as a cron expression.
    pub cron: String,
    /// The time zone these are in.
    pub zone: String,
    /// The next time, in milliseconds since 1970. If that has passed, no runner
    /// was able to start it yet. Nothing if a runner has yet to find it out.
    pub next: Option<i64>,
    /// The execution that was started last.
    pub last: Option<String>,
    /// Whether that one has not ended yet.
    pub is_running: bool,
    /// How often nothing was started because the one before had not ended.
    pub skipped: u64,
    /// Whether a living runner has it. Without one nothing is started: the
    /// application is down, or this is not in its code any more.
    pub has_runner: bool,
    /// Whether somebody holds it.
    pub is_held: bool,
    /// Who has held it or let it go.
    pub by: Option<Actor>,
    /// Why it is held.
    pub reason: Option<String>,
}

impl From<Entry> for Scheduled {
    fn from(entry: Entry) -> Self {
        let Rule {
            cron, zone, tenant, ..
        } = entry.rule;
        Self {
            name: entry.name,
            workflow: entry.workflow,
            tenant,
            cron,
            zone,
            next: entry.next.map(|time| time.0),
            last: entry.last,
            is_running: entry.is_running,
            skipped: entry.skipped,
            has_runner: entry.has_runner,
            is_held: entry.held,
            by: entry.by,
            reason: entry.reason,
        }
    }
}

impl<S: Store> Client<S> {
    /// The schedules of the store, by their names. A caller of a tenant gets
    /// those of the tenant, and hears neither who holds them nor why.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn schedules(&self) -> Result<Vec<Scheduled>, StoreError> {
        let tenant = self.tenant()?;
        let entries = self.store.schedules(DEAD_AFTER).await?;
        let mut all: Vec<_> = entries.into_iter().map(Scheduled::from).collect();
        if tenant.is_some() {
            all.retain(|schedule| schedule.tenant.as_deref() == tenant);
            for schedule in &mut all {
                (schedule.by, schedule.reason) = (None, None);
            }
        }
        Ok(all)
    }

    /// Lets a schedule start nothing any more. What it has started goes on.
    ///
    /// # Errors
    ///
    /// [`ActError::Forbidden`] for a caller of a tenant and an automated tool.
    /// [`ActError::NotApplicable`] without a reason, and
    /// [`StoreError::NotFound`] if there is no such schedule.
    pub async fn hold_schedule(&self, name: &str, reason: &str) -> Result<(), ActError> {
        self.concerns_all()?;
        let reason = cut(reason.trim().to_owned());
        if reason.is_empty() {
            let why = "to hold a schedule needs a reason".to_owned();
            return Err(ActError::NotApplicable(why));
        }
        self.set_held(name, Some(&reason)).await
    }

    /// Lets it go on with the next time from now. Nothing is made up for.
    ///
    /// # Errors
    ///
    /// As for [`hold_schedule`](Self::hold_schedule).
    pub async fn release_schedule(&self, name: &str) -> Result<(), ActError> {
        self.concerns_all()?;
        self.set_held(name, None).await
    }

    async fn set_held(&self, name: &str, reason: Option<&str>) -> Result<(), ActError> {
        let by = self.caller.actor();
        if !self.store.hold_schedule(name, &by, reason).await? {
            return Err(StoreError::NotFound.into());
        }
        let is_held = reason.is_some();
        tracing::info!(name, is_held, by = by.subject, reason, "a schedule was set");
        Ok(())
    }

    /// Deletes a schedule that is not in the code of the application any more.
    /// Its executions stay.
    ///
    /// # Errors
    ///
    /// [`ActError::NotApplicable`] if a living runner has it: that would create
    /// it again. Otherwise as for [`hold_schedule`](Self::hold_schedule).
    pub async fn delete_schedule(&self, name: &str) -> Result<(), ActError> {
        self.concerns_all()?;
        if self.store.delete_schedule(name, DEAD_AFTER).await? {
            let by = &self.caller.subject;
            tracing::info!(name, by, "a schedule was deleted");
            return Ok(());
        }
        let entries = self.store.schedules(DEAD_AFTER).await?;
        if entries.iter().any(|entry| entry.name == name) {
            let why = "a runner still has this schedule".to_owned();
            return Err(ActError::NotApplicable(why));
        }
        Err(StoreError::NotFound.into())
    }
}
