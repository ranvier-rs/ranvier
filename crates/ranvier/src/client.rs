//! Starting executions and asking things of them.

use crate::caller::{Actor, Caller};
use crate::flow::Workflow;
use crate::json::Json;
use crate::machine::plan::{Plan, is_id};
use crate::machine::record::{self, Cause, Record, Request, Started, Time};
use crate::machine::view::Phase;
use crate::operate::ActError;
#[cfg(test)]
use crate::operate::Acted;
#[cfg(test)]
use crate::operate::{Action, Decision};
use crate::runner::is_in_a_step;
use crate::step::Data;
#[cfg(feature = "postgres")]
use crate::store::PgStore;
use crate::store::{
    Appended, Birth, Call, Change, Changed, Head, Loaded, Positions, Store, StoreError, read,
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
/// this client. The ids belong to all tenants together: a start says
/// [`IdTaken`](StartError::IdTaken) if another one has the id, so do not let
/// tenants choose them.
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
    /// There is this execution already. Only
    /// [`Local::open`](crate::Local::open) says this: nobody can take part in a
    /// stream later.
    AlreadyStarted,
    /// There is an execution with this id and another input.
    InputDiffers,
    /// The id is used for something else.
    IdTaken,
    /// The store takes no new executions at the moment, see
    /// [`set_mode`](Client::set_mode).
    NotAccepting,
    /// The runner has another definition of this workflow by now, see
    /// [`Handle::replace_stream`](crate::Handle::replace_stream). Only
    /// [`Local::open`](crate::Local::open) says this.
    Replaced,
    /// The runner has stopped. Only a [`Local`](crate::Local) says this.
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
            Self::AlreadyStarted => "the stream was opened before",
            Self::InputDiffers => "there is an execution with this id and another input",
            Self::IdTaken => "the id is used for something else",
            Self::NotAccepting => "no new executions are taken at the moment",
            Self::Replaced => "the runner has another definition of this workflow",
            Self::NotRunning => "the runner has stopped",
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
#[derive(Clone)]
pub(crate) struct Prepared {
    pub(crate) id: String,
    pub(crate) started: Started,
    pub(crate) birth: Birth,
}

impl Prepared {
    /// The first write, which leaves the execution to any runner.
    pub(crate) fn change(&self) -> Change {
        Change {
            id: self.id.clone(),
            expect: 0,
            write: Uuid::new_v4(),
            head: Head {
                phase: Phase::Ready,
                step: None,
                reason: None,
                stands: false,
                wake_at: Some(Time::AT_ONCE),
                owner: None,
                plan: self.started.plan.clone(),
                positions: Positions::new(),
            },
            records: vec![Record::Started(self.started.clone())],
            calls: Call::Runners,
            birth: Some(self.birth.clone()),
            beside: Vec::new(),
            wakes: None,
        }
    }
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
        let new = self.prepare(&workflow.plan, id, input)?;
        self.write_start(new).await
    }

    /// Writes a start for any runner, unless it is there already.
    pub(crate) async fn write_start(&self, new: Prepared) -> Result<(), StartError> {
        match self.store.append(None, &new.change()).await? {
            Appended::Written => Ok(()),
            Appended::Changed(_) => self.is_same(&new).await,
            Appended::NotAccepting => self.turned_away(&new).await,
            Appended::RolledBack { .. } | Appended::Escaped => {
                Err(StartError::Store(StoreError::Unavailable))
            }
        }
    }

    pub(crate) fn prepare<I: Data>(
        &self,
        plan: &Arc<Plan>,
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
            plan: plan.fingerprint(),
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
            birth: Birth {
                plan: plan.clone(),
                belongs: is_in_a_step(),
            },
        })
    }

    /// Whether the execution that is there is the one that was to be started.
    pub(crate) async fn is_same(&self, new: &Prepared) -> Result<(), StartError> {
        self.compare(new, self.store.load(None, &new.id).await?)
    }

    /// The store takes nothing new. What is there already may be started again.
    pub(crate) async fn turned_away(&self, new: &Prepared) -> Result<(), StartError> {
        match self.store.load(None, &new.id).await? {
            None => Err(StartError::NotAccepting),
            found => self.compare(new, found),
        }
    }

    fn compare(&self, new: &Prepared, found: Option<Loaded>) -> Result<(), StartError> {
        let Some(found) = found else {
            // Deleted between the two: the caller may try again.
            return Err(StartError::Store(StoreError::Unavailable));
        };
        let Some(Record::Started(started)) = found.records.first() else {
            return Err(StartError::Store(StoreError::Corrupt(
                "it has no start".into(),
            )));
        };
        if found.workflow != new.birth.plan.name || started.caller.tenant != self.caller.tenant {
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

    pub(crate) async fn find(&self, id: &str) -> Result<Loaded, StoreError> {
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
        self.wait_for(&workflow.plan.name, id).await
    }

    pub(crate) async fn wait_for<O: Data>(
        &self,
        workflow: &str,
        id: &str,
    ) -> Result<Outcome<O>, StoreError> {
        let mut changes = self.store.changes();
        loop {
            let loaded = self.find(id).await?;
            if loaded.workflow != workflow {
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
    pub async fn cancel(&self, id: &str) -> Result<(), ActError> {
        self.request(id, Request::Cancel).await
    }

    /// Lets the execution begin nothing more, until it is resumed or cancelled.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached, there is no such execution, or its stream
    /// has not ended: the consumer waits.
    pub async fn pause(&self, id: &str) -> Result<(), ActError> {
        self.request(id, Request::Pause).await
    }

    /// Lets a paused execution go on.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn resume(&self, id: &str) -> Result<(), ActError> {
        self.request(id, Request::Resume).await
    }

    async fn request(&self, id: &str, what: Request) -> Result<(), ActError> {
        loop {
            let loaded = self.find(id).await?;
            if loaded.head.phase.has_ended() {
                return Ok(());
            }
            if what == Request::Pause {
                let plan = self.store.plan(None, &loaded.head.plan).await?;
                if plan.is_some_and(|plan| plan.stream().is_some()) {
                    let folded = read(&self.store, None, &loaded).await?;
                    if folded.state.needs_consumer(&folded.plan) {
                        let why = "a stream cannot be paused: its consumer waits";
                        return Err(ActError::NotApplicable(why.to_owned()));
                    }
                }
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
    pub(crate) async fn write(&self, loaded: Loaded, record: Record) -> Result<bool, StoreError> {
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
            beside: Vec::new(),
            wakes: None,
        };
        match self.store.append(None, &change).await? {
            Appended::Written => Ok(true),
            Appended::Changed(_) => Ok(false),
            Appended::RolledBack { .. } | Appended::Escaped | Appended::NotAccepting => {
                Err(StoreError::Unavailable)
            }
        }
    }

    /// Decides what a person decided about a step that waits, and another one
    /// approved. False if the step does not wait, or somebody was faster.
    #[cfg(test)]
    pub(crate) async fn settle(
        &self,
        id: &str,
        step: &str,
        decision: Decision,
    ) -> Result<bool, StoreError> {
        let step = step.to_owned();
        let revision = self.find(id).await?.revision;
        let action = Action::Settle { step, decision };
        let mut acted = self.act(id, revision, action, "I looked").await;
        if let Ok(Acted::Proposed { revision }) = acted {
            let other = self.by(Caller::new("lee"));
            acted = other.act(id, revision, Action::Approve, "").await;
        }
        match acted {
            Ok(_) => Ok(true),
            Err(ActError::Store(error)) => Err(error),
            Err(_) => Ok(false),
        }
    }
}

#[cfg(feature = "postgres")]
impl Client<PgStore> {
    /// Starts an execution as a part of a transaction of the application: both
    /// are there after the commit, or neither. A step with a
    /// [`Tx`](crate::Tx) can start others the same way. Starting it again does
    /// nothing, as with [`start`](Self::start).
    ///
    /// A runner finds it within five seconds. After the commit,
    /// [`wake`](Self::wake) tells it at once.
    ///
    /// # Errors
    ///
    /// See [`StartError`]. After [`StartError::Store`] the transaction may be
    /// of no use any more. If its isolation level is above READ COMMITTED, that
    /// is also the case when the mode of the store was changed since it began.
    pub async fn start_in<A, I: Data, O: Data>(
        &self,
        tx: &mut sqlx::PgConnection,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<(), StartError> {
        let new = self.prepare(&workflow.plan, id, input)?;
        let is_accepted = match self.store.append_in(tx, &new.change()).await? {
            Appended::Written => return Ok(()),
            appended => !matches!(appended, Appended::NotAccepting),
        };
        match self.store.load_in(tx, id).await? {
            None if !is_accepted => Err(StartError::NotAccepting),
            found => self.compare(&new, found),
        }
    }

    /// Tells the runners of an execution that [`start_in`](Self::start_in) has
    /// started, once its transaction is committed. If this is left out or gets
    /// lost, they find it a few seconds later.
    ///
    /// PostgreSQL would commit transactions that call others one after the
    /// other: that is why this is not a part of `start_in`.
    pub async fn wake(&self, id: &str) {
        self.store.tell(&[(id, 1, Call::Runners)]).await;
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
