//! Whether a store takes new executions, for all processes at once.

use crate::caller::Actor;
use crate::client::Client;
use crate::flow::cut;
use crate::operate::ActError;
use crate::store::{Store, StoreError};
use serde::{Deserialize, Serialize};

/// What a store takes. It belongs to the store and not to a process: those that
/// only start executions hear of it as well, and so does an older version of the
/// application that runs still.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Mode {
    /// Everything.
    #[default]
    Open,
    /// No new executions. Those that are there go on to their end, with the
    /// executions their steps start. When none is left that has not ended, the
    /// store is empty and stays so.
    Draining,
    /// No new executions, and no step and no undo of the others begins. Answers
    /// of steps that are under way, requests, signals and decisions are written.
    Stopped,
}

/// The [`Mode`] of a store, and how it came to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Setting {
    /// What the store takes now.
    pub mode: Mode,
    /// Who set it. Nobody if it was never set, or not by this library.
    pub by: Option<Actor>,
    /// Why.
    pub reason: Option<String>,
    /// When, in milliseconds since 1970.
    pub at: Option<i64>,
    /// Whether it takes only executions that are encrypted, see
    /// [`require_encryption`](Client::require_encryption).
    pub requires_encryption: bool,
}

impl<S: Store> Client<S> {
    /// What the store takes, and who has said so. A caller of a tenant hears
    /// neither who it was, nor why, nor when.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn mode(&self) -> Result<Setting, StoreError> {
        let mut setting = self.store.mode().await?;
        if self.caller.tenant.is_some() {
            (setting.by, setting.reason, setting.at) = (None, None, None);
        }
        Ok(setting)
    }

    /// Lets the store take nothing new, or stops it, or opens it again.
    ///
    /// When this returns, no execution begins any more that the mode does not
    /// allow, in no process, and not in a transaction either that was open
    /// before. Runners hear of [`Stopped`](Mode::Stopped) within five seconds.
    ///
    /// # Errors
    ///
    /// [`ActError::Forbidden`] for a caller of a tenant and an automated tool:
    /// it concerns everybody. [`ActError::Busy`] if a transaction that has
    /// started an execution stays open, see
    #[cfg_attr(feature = "postgres", doc = "[`start_in`](Self::start_in).")]
    #[cfg_attr(not(feature = "postgres"), doc = "`start_in`.")]
    /// [`ActError::NotApplicable`] without a reason.
    pub async fn set_mode(&self, mode: Mode, reason: &str) -> Result<(), ActError> {
        self.concerns_all()?;
        let reason = cut(reason.trim().to_owned());
        if reason.is_empty() {
            let why = "a new mode needs a reason".to_owned();
            return Err(ActError::NotApplicable(why));
        }
        let by = self.caller.actor();
        if !self.store.set_mode(mode, &by, &reason).await? {
            return Err(ActError::Busy);
        }
        tracing::info!(?mode, by = by.subject, reason, "the store has another mode");
        Ok(())
    }

    /// Lets the store take only executions whose values are encrypted, from now on
    /// and for good. Do this once every process has its [`Codec`](crate::Codec):
    /// one that was forgotten can start nothing then, and leaves nothing
    /// readable behind.
    ///
    /// Executions that are not encrypted go on as they are, and so do those that
    /// their steps wait for.
    ///
    /// # Errors
    ///
    /// [`ActError::Forbidden`] for a caller of a tenant and an automated tool.
    /// [`ActError::NotApplicable`] if this process has no codec itself.
    /// [`ActError::Busy`] as for [`set_mode`](Self::set_mode).
    pub async fn require_encryption(&self) -> Result<(), ActError> {
        self.concerns_all()?;
        if self.store.rules().codec.is_none() {
            let why = "this process has no codec".to_owned();
            return Err(ActError::NotApplicable(why));
        }
        if !self.store.require_encryption().await? {
            return Err(ActError::Busy);
        }
        let by = &self.caller.subject;
        tracing::info!(by, "the store takes only encrypted executions");
        Ok(())
    }

    /// Only for somebody who may decide for all tenants.
    pub(crate) fn concerns_all(&self) -> Result<(), ActError> {
        if self.caller.agent || self.caller.tenant.is_some() {
            return Err(ActError::Forbidden);
        }
        self.tenant()?;
        Ok(())
    }
}
