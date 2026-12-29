//! Starting executions and asking things of them.

use crate::caller::{Actor, Caller};
use crate::codec::{self, NewExecution, Seal};
use crate::flow::Workflow;
use crate::json::Json;
use crate::machine::plan::{Plan, is_id};
use crate::machine::record::{self, Cause, Record, Request, Time};
use crate::machine::state::{Folded, State};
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
    self, Appended, Beside, Birth, Call, Change, Changed, Head, Loaded, Positions, Store,
    StoreError, read,
};
use crate::trace::Traces;
use crate::upgrade::take_over;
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
    /// It means all tenants, and has said so.
    is_across: bool,
}

/// What a start found, see [`Client::start`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Started {
    /// There was none with this id: it begins now.
    New,
    /// It was started before with the same input. That may have been by an
    /// attempt that got no answer, so this does not say that somebody else did.
    Existing,
}

/// Why an execution did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StartError {
    /// An id has 1 to 255 bytes without `/`, spaces and characters that nobody sees, and
    /// does not start with `~`.
    BadId,
    /// The input cannot be written as JSON.
    BadInput,
    /// The input is larger than the store takes.
    TooLarge,
    /// This caller may not start it, see [`Workflow::allow`].
    Forbidden,
    /// It cannot be done again: it has not ended, it has succeeded, or a person
    /// closed it, so that effects may be left. Only
    /// [`restart`](Client::restart) says this.
    NotApplicable,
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
    /// The store takes only encrypted executions, and this process has no
    /// [`Codec`](crate::Codec).
    CodecRequired,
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
            Self::BadId => "an id has 1 to 255 bytes without `/`, spaces and characters that nobody sees, and does not start with `~`",
            Self::BadInput => "the input cannot be written as JSON",
            Self::TooLarge => "the input is too large",
            Self::Forbidden => "this caller may not start the workflow",
            Self::NotApplicable => "it has not ended, or not in a way that it can be done again",
            Self::AlreadyStarted => "the stream was opened before",
            Self::InputDiffers => "there is an execution with this id and another input",
            Self::IdTaken => "the id is used for something else",
            Self::NotAccepting => "no new executions are taken at the moment",
            Self::CodecRequired => "the store takes only encrypted executions",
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
        /// Why.
        reason: String,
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

/// An input as it is written, if the workflow can read it again.
pub(crate) fn checked_input<I: Data>(input: &I, limit: usize) -> Result<Json, StartError> {
    let input = Json::of(input).map_err(|_| StartError::BadInput)?;
    if input.text().len() > limit {
        return Err(StartError::TooLarge);
    }
    if input.read::<I>().is_err() {
        return Err(StartError::BadInput);
    }
    Ok(input)
}

/// A start that is ready to be written.
#[derive(Clone)]
pub(crate) struct Prepared {
    pub(crate) id: String,
    pub(crate) started: record::Started,
    pub(crate) birth: Birth,
    pub(crate) seal: Option<Seal>,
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
            after: 0,
            seal: self.seal.clone(),
            calls: Call::Runners,
            troubles: false,
            birth: Some(self.birth.clone()),
            beside: Vec::new(),
            wakes: None,
        }
    }
}

const NO_START: &str = "it has no start";

/// How often whoever waits looks again, in case it missed a change.
const LOOK_AGAIN: Duration = Duration::from_secs(5);

impl<S: Store> Client<S> {
    /// A client that acts as `ranvier:system`, without a tenant.
    pub fn new(store: S) -> Self {
        Self {
            store,
            caller: Caller::new("ranvier:system"),
            is_across: false,
        }
    }

    /// The same client in the name of this caller.
    #[must_use]
    pub fn by(&self, caller: Caller) -> Self {
        Self {
            store: self.store.clone(),
            caller,
            is_across: false,
        }
    }

    /// The same client, and the caller means the executions of all tenants. Only
    /// a store with `tenant_required` asks for this. Someone who has a tenant
    /// sees no more than before.
    #[must_use]
    pub fn across_tenants(&self) -> Self {
        Self {
            is_across: true,
            ..self.clone()
        }
    }

    /// The tenant whose executions there are for this client; nothing for all.
    pub(crate) fn tenant(&self) -> Result<Option<&str>, StoreError> {
        let tenant = self.caller.tenant.as_deref();
        if tenant.is_none() && !self.is_across && self.store.rules().by_tenant {
            return Err(StoreError::TenantRequired);
        }
        Ok(tenant)
    }

    /// Starts an execution. If there is one with the same id and the same
    /// input, nothing happens: a start can be repeated safely. The answer says
    /// which of them it was.
    ///
    /// # Errors
    ///
    /// See [`StartError`].
    pub async fn start<A, I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<Started, StartError> {
        let new = self.prepare_start(workflow, id, input).await?;
        self.write_start(new).await
    }

    /// Starts a new execution with the input of one that has failed or was
    /// cancelled, from the beginning: that one has undone what it did. It is in
    /// the journal which one it does again. To call this again with the same
    /// `new_id` does nothing.
    ///
    /// The one who does this is the caller of the new execution, in the tenant
    /// of the first one.
    ///
    /// # Errors
    ///
    /// [`StartError::NotApplicable`] if it did not end in one of these ways, or
    /// if an answer that came too late says that an effect may be left.
    /// [`StartError::BadInput`] if this version of the workflow does not take its
    /// input, with its [upgrades](crate::Upgrade): start a new one with another
    /// input then. Otherwise see [`StartError`].
    pub async fn restart<A, I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        new_id: &str,
    ) -> Result<Started, StartError> {
        let mut loaded = self.find(id).await?;
        if loaded.workflow != workflow.plan.name {
            return Err(StoreError::NotFound.into());
        }
        if !loaded.may_be_done_again() {
            return Err(StartError::NotApplicable);
        }
        let folded = read(&self.store, None, &mut loaded).await?;
        let mut again = self.clone();
        again.caller.tenant = folded.started.caller.tenant.clone();
        // As if it had just begun: an upgrade changes the input.
        let input = folded.state.root.input.clone();
        let begun = Folded {
            state: State::new(&folded.plan, input),
            ..folded
        };
        let limit = self.store.value_limit();
        let begun = take_over(&workflow.known(), &begun, &Positions::new(), limit);
        let begun = begun.map_err(|_| StartError::BadInput)?;
        let input = begun.state.root.input.read();
        let input: I = input.map_err(|_| StartError::BadInput)?;
        let new = again.prepare_start(workflow, new_id, &input).await?;
        again.start_again(loaded, new, None).await
    }

    /// Starts an execution that does one again that has ended, and notes it
    /// there.
    pub(crate) async fn start_again(
        &self,
        loaded: Loaded,
        mut new: Prepared,
        approved_by: Option<Actor>,
    ) -> Result<Started, StartError> {
        new.started.restarts = Some(loaded.id.clone());
        let record = Record::Restarted {
            id: new.id.clone(),
            by: self.caller.actor(),
            approved_by,
        };
        let note = Change::of(loaded, vec![record], Call::Nobody);
        let mut change = new.change();
        change.beside.push(Beside::Note(Box::new(note)));
        self.write_first(new, change).await
    }

    /// Deletes the executions of a workflow that ended longer ago than this, with
    /// their journals and with the executions that were started for their steps.
    /// Gives how many are gone.
    ///
    /// Some stay: those that an execution waits for that is there still, and
    /// those with an answer that came after they were settled without it. If a
    /// deleted id is started again, that is a new execution: keep them for longer
    /// than somebody may repeat a start.
    ///
    /// # Errors
    ///
    /// [`ActError::Forbidden`] for an automated tool. A caller of a tenant
    /// deletes those of the tenant.
    pub async fn purge(&self, workflow: &str, older_than: Duration) -> Result<u64, ActError> {
        if self.caller.agent {
            return Err(ActError::Forbidden);
        }
        let tenant = self.tenant()?;
        let (mut after, mut gone) = (String::new(), 0);
        while let Some((last, count)) = self
            .store
            .purge(workflow, older_than, tenant, &after)
            .await?
        {
            (after, gone) = (last, gone + count);
        }
        let by = &self.caller.subject;
        tracing::info!(workflow, by, gone, "executions were deleted");
        Ok(gone)
    }

    /// Writes a start for any runner, unless it is there already.
    pub(crate) async fn write_start(&self, new: Prepared) -> Result<Started, StartError> {
        let change = new.change();
        self.write_first(new, change).await
    }

    async fn write_first(&self, new: Prepared, change: Change) -> Result<Started, StartError> {
        match store::write(&self.store, None, &change).await? {
            Appended::Written => Ok(Started::New),
            Appended::Changed(_) => self.is_same(&new).await,
            Appended::NotAccepting => self.turned_away(&new, StartError::NotAccepting).await,
            Appended::NotSealed => self.turned_away(&new, StartError::CodecRequired).await,
            Appended::RolledBack { .. } | Appended::Escaped => {
                Err(StartError::Store(StoreError::Unavailable))
            }
        }
    }

    async fn prepare_start<A, I: Data, O: Data>(
        &self,
        workflow: &Workflow<A, I, O>,
        id: &str,
        input: &I,
    ) -> Result<Prepared, StartError> {
        let is_allowed = workflow.is_allowed(&self.caller, input);
        self.prepare(&workflow.plan, id, input, is_allowed).await
    }

    pub(crate) async fn prepare<I: Data>(
        &self,
        plan: &Arc<Plan>,
        id: &str,
        input: &I,
        is_allowed: bool,
    ) -> Result<Prepared, StartError> {
        if !is_id(id) {
            return Err(StartError::BadId);
        }
        self.tenant()?;
        if !is_allowed {
            return Err(StartError::Forbidden);
        }
        self.prepare_any(plan, id, input).await
    }

    /// The same without asking whether the caller may.
    pub(crate) async fn prepare_any<I: Data>(
        &self,
        plan: &Arc<Plan>,
        id: &str,
        input: &I,
    ) -> Result<Prepared, StartError> {
        let input = checked_input(input, self.store.value_limit())?;
        self.prepare_json(plan, id, input).await
    }

    pub(crate) async fn prepare_json(
        &self,
        plan: &Arc<Plan>,
        id: &str,
        input: Json,
    ) -> Result<Prepared, StartError> {
        let key = Uuid::new_v4().simple().to_string();
        let new = NewExecution {
            id,
            workflow: &plan.name,
            caller: &self.caller,
        };
        let seal = match &self.store.rules().codec {
            Some(codec) => Some(Seal::choose(&**codec, &new, &key).await?),
            None => None,
        };
        let started = record::Started {
            plan: plan.fingerprint(),
            input,
            key,
            sealed_by: seal.as_ref().map(|seal| seal.key.clone()),
            caller: self.caller.clone(),
            trace: Traces::current(),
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
            seal,
        })
    }

    /// Whether the execution that is there is the one that was to be started.
    pub(crate) async fn is_same(&self, new: &Prepared) -> Result<Started, StartError> {
        let found = self.store.load(None, &new.id).await?;
        self.compare(new, found).await
    }

    /// The store takes nothing new. What is there already may be started again.
    pub(crate) async fn turned_away(
        &self,
        new: &Prepared,
        why: StartError,
    ) -> Result<Started, StartError> {
        match self.store.load(None, &new.id).await? {
            None => Err(why),
            found => self.compare(new, found).await,
        }
    }

    async fn compare(&self, new: &Prepared, found: Option<Loaded>) -> Result<Started, StartError> {
        let Some(mut found) = found else {
            // Deleted between the two: the caller may try again.
            return Err(StartError::Store(StoreError::Unavailable));
        };
        let Some(Record::Started(started)) = found.records.first() else {
            return Err(StartError::Store(StoreError::Corrupt(NO_START.into())));
        };
        if found.workflow != new.birth.plan.name || started.caller.tenant != self.caller.tenant {
            return Err(StartError::IdTaken);
        }
        let again = &new.started.restarts;
        if again.is_some() && *again != started.restarts {
            return Err(StartError::IdTaken);
        }
        codec::open(&self.store, &mut found, None).await?;
        let Some(Record::Started(started)) = found.records.first() else {
            return Err(StartError::Store(StoreError::Corrupt(NO_START.into())));
        };
        // The keys of a map may have another order in every process.
        let value = |json: &Json| json.read::<Value>().ok();
        let same = started.input == new.started.input
            || value(&started.input).is_some_and(|input| Some(input) == value(&new.started.input));
        if same {
            Ok(Started::Existing)
        } else {
            Err(StartError::InputDiffers)
        }
    }

    pub(crate) async fn find(&self, id: &str) -> Result<Loaded, StoreError> {
        let tenant = self.tenant()?;
        let found = self.store.load(None, id).await?;
        let visible = |loaded: &Loaded| match loaded.records.first() {
            Some(Record::Started(started)) => {
                tenant.is_none() || tenant == started.caller.tenant.as_deref()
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
            let mut loaded = self.find(id).await?;
            if loaded.workflow != workflow {
                return Err(StoreError::NotFound);
            }
            if loaded.head.phase == Phase::Completed {
                codec::open(&self.store, &mut loaded, None).await?;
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
                return self.standing(loaded).await;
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

    async fn standing<O>(&self, mut loaded: Loaded) -> Result<Outcome<O>, StoreError> {
        let waits = match read(&self.store, None, &mut loaded).await {
            Ok(folded) => folded.state.view(&folded.plan).waits,
            Err(StoreError::Unavailable) => return Err(StoreError::Unavailable),
            // Whoever set it aside could not read it either.
            Err(_) if loaded.head.phase == Phase::Held => Vec::new(),
            Err(error) => return Err(error),
        };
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
            let mut loaded = self.find(id).await?;
            if loaded.head.phase.has_ended() {
                return Ok(());
            }
            if what == Request::Pause {
                let plan = self.store.plan(None, &loaded.head.plan).await?;
                if plan.is_some_and(|plan| plan.stream().is_some()) {
                    let folded = read(&self.store, None, &mut loaded).await?;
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
        let mut change = Change::of(loaded, vec![record], Call::Runners);
        change.head.wake_at = Some(Time::AT_ONCE);
        change.head.stands = false;
        match store::write(&self.store, None, &change).await? {
            Appended::Written => Ok(true),
            Appended::Changed(_) => Ok(false),
            Appended::RolledBack { .. }
            | Appended::Escaped
            | Appended::NotAccepting
            | Appended::NotSealed => Err(StoreError::Unavailable),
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
    ) -> Result<Started, StartError> {
        let new = self.prepare_start(workflow, id, input).await?;
        let why = match self.store.append_in(tx, &new.change()).await? {
            Appended::Written => return Ok(Started::New),
            Appended::NotAccepting => Some(StartError::NotAccepting),
            Appended::NotSealed => Some(StartError::CodecRequired),
            _ => None,
        };
        match (self.store.load_in(tx, id).await?, why) {
            (None, Some(why)) => Err(why),
            (found, _) => self.compare(&new, found).await,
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
        record::End::Closed { by, reason, .. } => End::Closed { by, reason },
    })
}
