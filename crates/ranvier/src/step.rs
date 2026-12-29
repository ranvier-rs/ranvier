//! What a step gets and what it answers.

use crate::caller::Caller;
use crate::json::Json;
use crate::stream::Outflow;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// A value that can be written to the journal.
pub trait Data: Serialize + DeserializeOwned + Send + 'static {}
impl<T: Serialize + DeserializeOwned + Send + 'static> Data for T {}

/// Why a step did not succeed.
///
/// No error turns into this by itself: only whoever writes the step knows
/// whether its effect happened. The reasons end in the journal and in front of
/// operators, so they are texts and not errors, which may contain anything.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Failure {
    /// The effect surely did not happen.
    Refused(String),
    /// The effect surely did not happen, and it is worth another try.
    Temporary(String),
    /// The same, but not before this time has passed: what was asked says so,
    /// as with `Retry-After`. It stands for the pause of
    /// [`Retry`](crate::Retry), which still says how often.
    Later(String, Duration),
    /// Nobody knows whether the effect happened. The execution waits for a
    /// person, unless the step may be repeated.
    Unknown(String),
    /// The step stopped without an effect because of [`Cx::stop_requested`].
    /// This uses no attempt. If nobody asked, it counts as `Temporary`.
    Interrupted,
}

impl Failure {
    /// The effect surely did not happen.
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused(reason.into())
    }

    /// The effect surely did not happen, and it is worth another try.
    pub fn temporary(reason: impl Into<String>) -> Self {
        Self::Temporary(reason.into())
    }

    /// The effect surely did not happen, and it is worth another try after this
    /// time.
    pub fn later(reason: impl Into<String>, after: Duration) -> Self {
        Self::Later(reason.into(), after)
    }

    /// Nobody knows whether the effect happened.
    pub fn unknown(reason: impl Into<String>) -> Self {
        Self::Unknown(reason.into())
    }

    /// An error of SQL in a transaction of the runner. The transaction is rolled
    /// back, so this is [`Temporary`](Self::Temporary). Only the code of the
    /// error is kept: its text can contain values.
    #[cfg(feature = "postgres")]
    #[allow(clippy::needless_pass_by_value)] // for `map_err`
    pub fn database(error: sqlx::Error) -> Self {
        let code = error.as_database_error().and_then(|error| error.code());
        Self::Temporary(match code {
            Some(code) => format!("the database refused ({code})"),
            None => "the database could not be asked".to_owned(),
        })
    }
}

/// Why a step is asked to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stop {
    /// The execution was cancelled.
    Cancel,
    /// A lane that runs beside this one was refused.
    Refused,
    /// The execution was paused.
    Pause,
    /// The process ends. Another runner goes on.
    Shutdown,
}

/// What a step knows about itself. It is cheap to clone and borrows nothing,
/// and it gives access to the resources of the application.
pub struct Cx<A> {
    app: Arc<A>,
    attempt: Arc<Attempt>,
}

/// One attempt of a step or of an undo.
pub(crate) struct Attempt {
    pub(crate) execution: String,
    pub(crate) key: String,
    pub(crate) number: u32,
    pub(crate) caller: Caller,
    pub(crate) input: Json,
    pub(crate) stop: watch::Receiver<Option<Stop>>,
    /// For a step that hands out items.
    pub(crate) outflow: Option<Arc<Outflow>>,
    /// The last position of the stream of the workflow.
    pub(crate) mark: Option<Json>,
}

impl<A> Clone for Cx<A> {
    fn clone(&self) -> Self {
        Self {
            app: self.app.clone(),
            attempt: self.attempt.clone(),
        }
    }
}

impl<A> Deref for Cx<A> {
    type Target = A;

    fn deref(&self) -> &A {
        &self.app
    }
}

impl<A> Cx<A> {
    pub(crate) fn new(app: Arc<A>, attempt: Attempt) -> Self {
        Self {
            app,
            attempt: Arc::new(attempt),
        }
    }

    /// The id of the execution.
    pub fn execution_id(&self) -> &str {
        &self.attempt.execution
    }

    /// A key for whoever takes the effect of this step: the same for all of its
    /// attempts, another one for its undo.
    pub fn idempotency_key(&self) -> &str {
        &self.attempt.key
    }

    /// The input of the execution.
    ///
    /// # Errors
    ///
    /// If it is not a value of this type.
    pub fn input<I: DeserializeOwned>(&self) -> Result<I, serde_json::Error> {
        self.attempt.input.read()
    }

    /// The number of this attempt, from 1.
    pub fn attempt(&self) -> u32 {
        self.attempt.number
    }

    /// Who started the execution.
    pub fn caller(&self) -> &Caller {
        &self.attempt.caller
    }

    /// How far the stream of the workflow said that it has come, for the steps
    /// after it and the undos of those before it. There is nothing if it said
    /// nothing.
    ///
    /// # Errors
    ///
    /// If it is not a value of this type.
    pub fn mark<P: DeserializeOwned>(&self) -> Result<Option<P>, serde_json::Error> {
        self.attempt.mark.as_ref().map(Json::read).transpose()
    }

    pub(crate) fn of_attempt(&self) -> &Attempt {
        &self.attempt
    }

    /// Ends when the step is asked to stop. A step that takes long and can stop
    /// without an effect waits for this beside its work and then answers
    /// [`Failure::Interrupted`]. An undo does not see that the execution was
    /// cancelled.
    pub async fn stop_requested(&self) -> Stop {
        let mut stop = self.attempt.stop.clone();
        // The runner holds the other end as long as it waits for the step.
        let stopped = stop.wait_for(Option::is_some).await;
        match stopped.ok().and_then(|stop| *stop) {
            Some(stop) => stop,
            None => std::future::pending().await,
        }
    }
}

/// One round of a repeated transaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Round<P, O> {
    /// It came this far. The next round gets the position.
    More(P),
    /// It is done, with this result.
    Done(O),
}
