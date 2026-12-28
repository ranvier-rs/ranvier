//! Starting executions and asking things of them.

use crate::caller::{Actor, Caller};
use crate::flow::Workflow;
use crate::json::Json;
#[cfg(test)]
use crate::machine::decide::Said;
use crate::machine::plan::{Plan, is_id};
use crate::machine::record::{self, Cause, Record, Request, Started, Time};
use crate::machine::view::Phase;
use crate::step::Data;
use crate::store::{
    Appended, Call, Change, Changed, Head, Loaded, Positions, Store, StoreError, read,
};
use serde_json::Value;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

/// Starts executions and asks things of them. It needs none of the resources
/// that the steps need. It is cheap to clone.
///
/// If the caller belongs to a tenant, only executions of that tenant exist for
/// this client.
#[derive(Clone, Debug)]
pub struct Client<S> {
    pub(crate) store: S,
    pub(crate) caller: Caller,
}

/// Why an execution did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartError {
    /// An id has 1 to 255 bytes without `/`, spaces and control characters, and
    /// does not start with `~`.
    BadId,
    /// The input cannot be written as JSON.
    BadInput,
    /// The input is larger than the store takes.
    TooLarge,
    /// There is an execution with this id and another input.
    InputDiffers,
    /// The id is used for something else.
    IdTaken,
    /// No runner runs here. Only a [`Local`](crate::Local) says this.
    NotRunning,
    /// The store did not answer. The execution may have started: the same call
    /// again is safe.
    Store(StoreError),
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadId => "an id has 1 to 255 bytes without `/`, spaces and control characters, and does not start with `~`",
            Self::BadInput => "the input cannot be written as JSON",
            Self::TooLarge => "the input is too large",
            Self::InputDiffers => "there is an execution with this id and another input",
            Self::IdTaken => "the id is used for something else",
            Self::NotRunning => "the runner does not run",
            Self::Store(error) => return error.fmt(f),
        })
    }
}

impl std::error::Error for StartError {}

impl From<StoreError> for StartError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// How an execution stands when it does not go on by itself any more.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome<O> {
    /// It has ended.
    Ended(End<O>),
    /// A person has to decide. With lanes, more than one step can wait.
    Held(Vec<Held>),
    /// It was paused.
    Paused,
}

/// How an execution ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum End<O> {
    /// Every step succeeded.
    Completed(O),
    /// A step was refused, and everything before it is undone.
    #[non_exhaustive]
    Failed {
        /// The address of the step.
        step: String,
        /// What kind of failure it was.
        cause: Cause,
        /// What the step said.
        reason: String,
    },
    /// It was cancelled, and everything is undone.
    #[non_exhaustive]
    Cancelled {
        /// Who cancelled it.
        by: Actor,
    },
    /// A person ended it as it was. Effects may be left.
    #[non_exhaustive]
    Closed {
        /// Who closed it.
        by: Actor,
    },
}

/// A step that waits for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Held {
    /// The address of the step.
    pub step: String,
    /// Why it waits.
    pub reason: String,
}

/// A start that is ready to be written.
pub(crate) struct Prepared {
    pub(crate) id: String,
    pub(crate) started: Started,
    pub(crate) plan: Arc<Plan>,
}

/// How often whoever waits looks again, in case it missed a change.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

impl<S: Store> Client<S> {
    /// A client that acts as `ranvier:system`, without a tenant.
    pub fn new(store: S) -> Self {
        Self {
            store,
            caller: Caller::new("ranvier:system"),
        }
    }

    /// The same client in the name of this caller.
    #[must_use]
    pub fn by(&self, caller: Caller) -> Self {
        Self {
            store: self.store.clone(),
            caller,
        }
    }

    /// Starts an execution. If there is one with the same id and the same
    /// input, nothing happens: a start can be repeated safely.
    ///
    /// # Errors
    ///
    /// See [`StartError`].
    pub async fn start<A, I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<(), StartError> {
        let new = self.prepare(workflow, id, input)?;
        self.write_start(new).await
    }

    /// Writes a start for any runner, unless it is there already.
    pub(crate) async fn write_start(&self, new: Prepared) -> Result<(), StartError> {
        let change = Change {
            id: new.id.clone(),
            expect: 0,
            write: Uuid::new_v4(),
            head: Head {
                phase: Phase::Ready,
                step: None,
                reason: None,
                stands: false,
                wake_at: Some(Time::AT_ONCE),
                owner: None,
                plan: new.started.plan.clone(),
                positions: Positions::new(),
            },
            records: vec![Record::Started(new.started.clone())],
            calls: Call::Runners,
            birth: Some(new.plan.clone()),
        };
        match self.store.append(None, &change).await? {
            Appended::Written => Ok(()),
            Appended::Changed(_) => self.is_same(&new).await,
            Appended::RolledBack { .. } | Appended::Escaped => {
                Err(StartError::Store(StoreError::Unavailable))
            }
        }
    }

    pub(crate) fn prepare<A, I: Data, O>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<Prepared, StartError> {
        if !is_id(id) {
            return Err(StartError::BadId);
        }
        let input = Json::of(input).map_err(|_| StartError::BadInput)?;
        if input.text().len() > self.store.value_limit() {
            return Err(StartError::TooLarge);
        }
        if input.read::<I>().is_err() {
            return Err(StartError::BadInput);
        }
        let started = Started {
            plan: workflow.plan.fingerprint(),
            input,
            key: Uuid::new_v4().simple().to_string(),
            caller: self.caller.clone(),
            trace: None,
            parent: None,
            restarts: None,
        };
        Ok(Prepared {
            id: id.to_owned(),
            started,
            plan: workflow.plan.clone(),
        })
    }

    /// Whether the execution that is there is the one that was to be started.
    async fn is_same(&self, new: &Prepared) -> Result<(), StartError> {
        let Some(found) = self.store.load(None, &new.id).await? else {
            // Deleted between the two: the caller may try again.
            return Err(StartError::Store(StoreError::Unavailable));
        };
        let Some(Record::Started(started)) = found.records.first() else {
            return Err(StartError::Store(StoreError::Corrupt(
                "it has no start".into(),
            )));
        };
        if found.workflow != new.plan.name || started.caller.tenant != self.caller.tenant {
            return Err(StartError::IdTaken);
        }
        // The keys of a map may have another order in every process.
        let value = |json: &Json| json.read::<Value>().ok();
        let same = started.input == new.started.input
            || value(&started.input).is_some_and(|input| Some(input) == value(&new.started.input));
        if same {
            Ok(())
        } else {
            Err(StartError::InputDiffers)
        }
    }

    async fn find(&self, id: &str) -> Result<Loaded, StoreError> {
        let found = self.store.load(None, id).await?;
        let visible = |loaded: &Loaded| match loaded.records.first() {
            Some(Record::Started(started)) => {
                self.caller.tenant.is_none() || self.caller.tenant == started.caller.tenant
            }
            _ => false,
        };
        found.filter(visible).ok_or(StoreError::NotFound)
    }

    /// Waits until the execution ends or does not go on by itself.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached, there is no such execution, or its
    /// result is not an `O`.
    pub async fn wait<A, I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
    ) -> Result<Outcome<O>, StoreError> {
        let mut changes = self.store.changes();
        loop {
            let loaded = self.find(id).await?;
            if loaded.workflow != workflow.plan.name {
                return Err(StoreError::NotFound);
            }
            if let Some(Record::Ended(end)) = loaded
                .records
                .iter()
                .rev()
                .find(|record| matches!(record, Record::Ended(_)))
            {
                return Ok(Outcome::Ended(typed(end)?));
            }
            if loaded.head.stands {
                return self.standing(&loaded).await;
            }
            let changed = async {
                loop {
                    match changes.recv().await {
                        Ok(Changed::One {
                            id: other,
                            revision,
                            ..
                        }) if *other != *id || revision <= loaded.revision => {}
                        Ok(_) | Err(RecvError::Lagged(_)) => return,
                        Err(RecvError::Closed) => std::future::pending().await,
                    }
                }
            };
            _ = tokio::time::timeout(LOOK_AGAIN, changed).await;
        }
    }

    async fn standing<O>(&self, loaded: &Loaded) -> Result<Outcome<O>, StoreError> {
        let folded = read(&self.store, None, loaded).await?;
        let waits = folded.state.view(&folded.plan).waits;
        let mut held: Vec<_> = waits
            .into_iter()
            .map(|waits| Held {
                step: waits.step,
                reason: waits.reason,
            })
            .collect();
        if held.is_empty() && loaded.head.phase == Phase::Held {
            // Only the runner knows this one: it could not read a value.
            let of = |text: &Option<String>| text.clone().unwrap_or_default();
            held.push(Held {
                step: of(&loaded.head.step),
                reason: of(&loaded.head.reason),
            });
        }
        Ok(if held.is_empty() {
            Outcome::Paused
        } else {
            Outcome::Held(held)
        })
    }

    /// Asks the execution to stop and to undo what it did. Steps that are under
    /// way see this at [`Cx::stop_requested`](crate::Cx::stop_requested) and are
    /// waited for. This cannot be taken back. An execution that has ended stays
    /// as it is.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn cancel(&self, id: &str) -> Result<(), StoreError> {
        self.request(id, Request::Cancel).await
    }

    /// Lets the execution begin nothing more, until it is resumed or cancelled.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn pause(&self, id: &str) -> Result<(), StoreError> {
        self.request(id, Request::Pause).await
    }

    /// Lets a paused execution go on.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn resume(&self, id: &str) -> Result<(), StoreError> {
        self.request(id, Request::Resume).await
    }

    async fn request(&self, id: &str, what: Request) -> Result<(), StoreError> {
        loop {
            let loaded = self.find(id).await?;
            if loaded.head.phase.has_ended() {
                return Ok(());
            }
            let record = Record::Requested {
                what,
                by: self.caller.actor(),
            };
            if self.write(loaded, record).await? {
                return Ok(());
            }
        }
    }

    /// Writes a record that somebody outside of the runner decided on. A
    /// runner looks at it next. False if another write came first.
    async fn write(&self, loaded: Loaded, record: Record) -> Result<bool, StoreError> {
        let change = Change {
            id: loaded.id,
            expect: loaded.revision,
            write: Uuid::new_v4(),
            records: vec![record],
            head: Head {
                wake_at: Some(Time::AT_ONCE),
                stands: false,
                ..loaded.head
            },
            calls: Call::Runners,
            birth: None,
        };
        match self.store.append(None, &change).await? {
            Appended::Written => Ok(true),
            Appended::Changed(_) => Ok(false),
            Appended::RolledBack { .. } | Appended::Escaped => Err(StoreError::Unavailable),
        }
    }

    // Not public before the operations for people are.
    #[cfg(test)]
    /// Writes what a person decided about a step that waits.
    pub(crate) async fn settle(
        &self,
        id: &str,
        step: &str,
        said: Said,
        reason: &str,
    ) -> Result<bool, StoreError> {
        let loaded = self.find(id).await?;
        let folded = read(&self.store, None, &loaded).await?;
        let Ok((undo, decision)) = folded.state.settle(&folded.plan, step, said) else {
            return Ok(false);
        };
        let record = Record::Settled {
            step: step.to_owned(),
            undo,
            decision,
            by: self.caller.actor(),
            reason: reason.to_owned(),
            approved_by: None,
        };
        self.write(loaded, record).await
    }
}

fn typed<O: Data>(end: &record::End) -> Result<End<O>, StoreError> {
    Ok(match end.clone() {
        record::End::Completed { value } => {
            let unread = |_| StoreError::Corrupt("the result has another type".into());
            End::Completed(value.read().map_err(unread)?)
        }
        record::End::Failed(failed) => End::Failed {
            step: failed.step,
            cause: failed.cause,
            reason: failed.reason,
        },
        record::End::Cancelled { by } => End::Cancelled { by },
        record::End::Closed { by } => End::Closed { by },
    })
}
