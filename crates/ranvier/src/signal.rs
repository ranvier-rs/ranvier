//! Answers from outside that an execution waits for.

use crate::caller::Caller;
use crate::client::Client;
use crate::json::Json;
use crate::machine::record::Record;
use crate::machine::wait::Nowhere;
use crate::step::Data;
use crate::store::{Store, StoreError, read};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// An answer that comes from outside, with its name and its type. Make it a
/// constant: the workflow that waits for it, see
/// [`Flow::wait_for`](crate::Flow::wait_for), and whoever sends it, see
/// [`Client::signal`], use the same one.
///
/// ```
/// # use ranvier::Signal;
/// const APPROVAL: Signal<bool> =
///     Signal::new("approval").allow(|caller, _| caller.roles.iter().any(|role| role == "manager"));
/// ```
pub struct Signal<T> {
    name: &'static str,
    allow: Option<Allow<T>>,
}

type Allow<T> = fn(&Caller, &T) -> bool;

impl<T> Clone for Signal<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Signal<T> {}

impl<T> fmt::Debug for Signal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signal({:?})", self.name)
    }
}

impl<T> Signal<T> {
    /// A signal that every caller of the application may send. Its name is that
    /// of the step that waits for it.
    pub const fn new(name: &'static str) -> Self {
        Self { name, allow: None }
    }

    /// Who may answer what. An answer that is not allowed is not taken for one.
    ///
    /// It is a constant, so the rule is a function that knows only the caller and
    /// the value. Whatever depends on a configuration is asked before the signal
    /// is sent, or turned into roles of the caller.
    ///
    /// The definition says that there is such a rule. Another constant with the
    /// same name and without a rule does not get past it.
    #[must_use]
    pub const fn allow(self, test: Allow<T>) -> Self {
        Self {
            name: self.name,
            allow: Some(test),
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn is_guarded(&self) -> bool {
        self.allow.is_some()
    }
}

/// What came from outside, and from whom.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Answer<T> {
    /// The value that was sent.
    pub value: T,
    /// Who sent it.
    pub by: Caller,
}

/// Why a signal was not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignalError {
    /// The definition of the execution has no such signal, or not in this lane.
    NoSuchSignal,
    /// More than one lane waits for this signal. Say which one is meant with
    /// [`Client::signal_within`].
    Ambiguous,
    /// This caller may not send it, see [`Signal::allow`].
    Forbidden,
    /// Another value was sent before.
    AlreadyAnswered,
    /// It is not waited for any more: the time is over, another way was chosen,
    /// or the execution is over or is to stop.
    TooLate,
    /// The value cannot be written as JSON.
    BadValue,
    /// The value is larger than the store takes.
    TooLarge,
    /// The store did not answer, or there is no such execution. If it did not
    /// answer, the same call again is safe.
    Store(StoreError),
}

impl fmt::Display for SignalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSuchSignal => "the execution does not wait for a signal of this name there",
            Self::Ambiguous => "more than one lane waits for this signal",
            Self::Forbidden => "this caller may not send the signal",
            Self::AlreadyAnswered => "another value was sent before",
            Self::TooLate => "the signal is not waited for any more",
            Self::BadValue => "the value cannot be written as JSON",
            Self::TooLarge => "the value is too large",
            Self::Store(error) => return error.fmt(f),
        })
    }
}

impl std::error::Error for SignalError {}

impl From<StoreError> for SignalError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl<S: Store> Client<S> {
    /// Answers an execution that waits for this signal, or will. The first
    /// answer counts. To send the same value again is no error and changes
    /// nothing.
    ///
    /// # Errors
    ///
    /// See [`SignalError`].
    pub async fn signal<T: Data>(
        &self,
        id: &str,
        signal: &Signal<T>,
        value: &T,
    ) -> Result<(), SignalError> {
        self.send(id, None, signal, value).await
    }

    /// The same for the step in this lane, such as `pack/3` for the fourth item
    /// of the list before `pack`.
    ///
    /// # Errors
    ///
    /// See [`SignalError`].
    pub async fn signal_within<T: Data>(
        &self,
        id: &str,
        lane: &str,
        signal: &Signal<T>,
        value: &T,
    ) -> Result<(), SignalError> {
        self.send(id, Some(lane), signal, value).await
    }

    async fn send<T: Data>(
        &self,
        id: &str,
        lane: Option<&str>,
        signal: &Signal<T>,
        value: &T,
    ) -> Result<(), SignalError> {
        let is_allowed = signal.allow.map(|allow| allow(&self.caller, value));
        let value = Json::of(value).map_err(|_| SignalError::BadValue)?;
        if value.read::<T>().is_err() {
            return Err(SignalError::BadValue);
        }
        if value.text().len() > self.store.value_limit() {
            return Err(SignalError::TooLarge);
        }
        loop {
            let mut loaded = self.find(id).await?;
            let folded = read(&self.store, None, &mut loaded).await?;
            let place = folded.state.place_of(&folded.plan, signal.name, lane);
            let place = place.map_err(|nowhere| match nowhere {
                Nowhere::Unknown => SignalError::NoSuchSignal,
                Nowhere::Ambiguous => SignalError::Ambiguous,
            })?;
            if !is_allowed.unwrap_or(!place.guarded) {
                return Err(SignalError::Forbidden);
            }
            if let Some(answer) = folded.state.signals.get(&place.address) {
                // The keys of a map may have another order in every process.
                let sent = value.read::<Value>().ok();
                let is_same = |answer: Answer<Value>| Some(answer.value) == sent;
                return if answer.read().is_ok_and(is_same) {
                    Ok(())
                } else {
                    Err(SignalError::AlreadyAnswered)
                };
            }
            if place.is_over {
                return Err(SignalError::TooLate);
            }
            let record = Record::Signalled {
                step: place.address,
                value: value.clone(),
                by: self.caller.clone(),
            };
            if self.write(loaded, record).await? {
                return Ok(());
            }
        }
    }
}
