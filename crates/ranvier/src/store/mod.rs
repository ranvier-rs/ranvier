//! Where the journals are.

mod memory;
#[cfg(feature = "postgres")]
mod postgres;
mod shelf;

pub use memory::{MemoryShelf, MemoryStore, MemoryTransaction};
#[cfg(all(test, feature = "postgres"))]
pub(crate) use postgres::tests::EffectTable;
#[cfg(feature = "postgres")]
pub use postgres::{PgStore, Tx};
pub use shelf::{Shelf, ShelfError, ShelfStore, ShelfTransaction};

/// What a step gets whose effect is a transaction.
#[cfg(feature = "postgres")]
pub(crate) type Work = Tx;
/// Without a store that has transactions there is none.
#[cfg(not(feature = "postgres"))]
#[derive(Debug)]
pub enum Work {}

use crate::alive::Sign;
use crate::caller::Actor;
use crate::codec::{Codec, Seal};
use crate::json::Json;
use crate::look::{Filter, Summary};
use crate::machine::plan::Plan;
use crate::machine::record::{End, Record, Started, Time};
use crate::machine::state::{Folded, State};
use crate::machine::view::Phase;
use crate::mode::{Mode, Setting};
use crate::schedule::{Advance, Entry};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

/// A place for journals. Ranvier implements it; an application chooses one.
pub trait Store: backend::Backend {}
impl<S: backend::Backend> Store for S {}

/// Why a store did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreError {
    /// There is no execution with this id.
    NotFound,
    /// The database did not answer, or not in time. The cause is in the log
    /// only: it may contain addresses and names. What was to be written may be
    /// there, or may still come: look, or do the same again, which changes
    /// nothing if it is there.
    Unavailable,
    /// The journal does not fit its definition: something else wrote to it.
    Corrupt(String),
    /// The tables do not exist. Create them, or apply their SQL.
    NotInitialized,
    /// Another version of Ranvier made the tables.
    #[non_exhaustive]
    Format {
        /// The version of their format.
        found: i32,
    },
    /// The prefix of the tables is not a name.
    Prefix(String),
    /// The values are encrypted, and this store has no [`Codec`].
    CodecRequired,
    /// The key with this name is gone, and with it the values.
    Erased(String),
    /// The store wants to know whose executions are meant, see
    /// [`across_tenants`](crate::Client::across_tenants).
    TenantRequired,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no execution with this id"),
            Self::Unavailable => f.write_str("the store cannot be reached"),
            Self::Corrupt(why) => write!(f, "the journal cannot be read: {why}"),
            Self::NotInitialized => f.write_str("the tables of the store do not exist"),
            Self::Format { found } => {
                write!(
                    f,
                    "the store has format {found}, which this version does not know"
                )
            }
            Self::Prefix(why) => write!(f, "the prefix of the tables cannot be used: {why}"),
            Self::CodecRequired => f.write_str("the values are encrypted, and there is no codec"),
            Self::Erased(key) => write!(f, "there is no key {key:?} any more"),
            Self::TenantRequired => f.write_str("the caller has no tenant"),
        }
    }
}

impl std::error::Error for StoreError {}

pub(crate) type Result<T, E = StoreError> = std::result::Result<T, E>;

/// How far a repeated step has come. Kept beside the journal: ten thousand
/// rounds are not ten thousand records.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Position {
    pub(crate) value: Json,
    /// The attempt that wrote it.
    pub(crate) attempt: u32,
    /// How often it was written.
    pub(crate) count: u64,
}

pub(crate) type Positions = BTreeMap<String, Position>;

/// What changes in the row of an execution with every write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Head {
    pub(crate) phase: Phase,
    pub(crate) step: Option<String>,
    pub(crate) reason: Option<String>,
    pub(crate) stands: bool,
    pub(crate) wake_at: Option<Time>,
    pub(crate) owner: Option<Uuid>,
    /// The fingerprint of the definition it goes on with.
    pub(crate) plan: String,
    pub(crate) positions: Positions,
}

/// Who is to hear of a write at once. Whoever misses it looks again in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Call {
    Nobody,
    /// Whoever waits for the execution: it ended, or does not go on by itself.
    Waiters,
    /// Runners have something to do now, and waiters may see it as well.
    Runners,
    /// Whoever waits, and those who tell of trouble.
    Troubled,
}

/// One write: all of it, or nothing.
#[derive(Clone, Debug)]
pub struct Change {
    pub(crate) id: String,
    /// The revision this was decided on. Everything depends on this: if
    /// another write came first, this one does nothing.
    pub(crate) expect: u64,
    /// Finds the write again if its confirmation is lost.
    pub(crate) write: Uuid,
    pub(crate) records: Vec<Record>,
    /// How many records there are before these.
    pub(crate) after: u64,
    /// Encrypts what is readable here, if the execution is encrypted.
    pub(crate) seal: Option<Seal>,
    pub(crate) head: Head,
    pub(crate) calls: Call,
    /// It has failed, or a person has to look at something new.
    pub(crate) troubles: bool,
    /// The definition, for the first write, which expects revision 0. Its first
    /// record is the start.
    pub(crate) birth: Option<Birth>,
    /// What happens with the executions its steps wait for.
    pub(crate) beside: Vec<Beside>,
    /// The parent, if this is the end: it may go on. It gets a new revision, so
    /// that a write that was decided without the end does nothing.
    pub(crate) wakes: Option<String>,
}

/// What the first write of an execution brings.
#[derive(Clone, Debug)]
pub(crate) struct Birth {
    pub(crate) plan: Arc<Plan>,
    /// A step has started it, so that it is a part of what is there already and
    /// does not depend on the mode of the store. While the step runs, its own
    /// execution has not ended: a store without one that has not ended is empty.
    pub(crate) belongs: bool,
}

/// What a write does to an execution that a step waits for. A store that locks
/// one after the other locks the parent last, here and at the end of a child:
/// otherwise two writes could wait for each other.
#[derive(Clone, Debug)]
pub(crate) enum Beside {
    /// Starts one for a step of this execution.
    Start(Box<Change>),
    /// Notes in one that has ended that this execution does it again. If it was
    /// written meanwhile, the whole write does nothing.
    Note(Box<Change>),
    /// Asks it to cancel, unless it has ended.
    Cancel { id: String, by: Actor },
    /// This execution tells of the trouble of another one, up to this number.
    /// If somebody has done that already, the whole write does nothing.
    Told { id: String, number: u64 },
    /// This execution is that of a time of a schedule, which goes on to the next
    /// one. If it is not as it was, the whole write does nothing.
    #[cfg_attr(not(feature = "schedule"), allow(dead_code))]
    Advance(Box<Advance>),
}

impl Change {
    /// A write to an execution that was read.
    pub(crate) fn of(loaded: Loaded, records: Vec<Record>, calls: Call) -> Self {
        Self {
            expect: loaded.revision,
            write: Uuid::new_v4(),
            after: loaded.records.len() as u64,
            seal: loaded.seal,
            records,
            head: loaded.head,
            id: loaded.id,
            calls,
            troubles: false,
            birth: None,
            beside: Vec::new(),
            wakes: None,
        }
    }

    /// As it is to be stored.
    fn sealed(&self) -> Cow<'_, Self> {
        let Some(seal) = &self.seal else {
            return Cow::Borrowed(self);
        };
        let mut change = self.clone();
        change.seal = None;
        seal.close_records(change.after, &mut change.records);
        seal.close_positions(&mut change.head.positions);
        for beside in &mut change.beside {
            if let Beside::Start(child) | Beside::Note(child) = beside {
                **child = child.sealed().into_owned();
            }
        }
        Cow::Owned(change)
    }
}

/// An execution as it was read.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub(crate) id: String,
    pub(crate) revision: u64,
    pub(crate) workflow: String,
    pub(crate) head: Head,
    pub(crate) records: Vec<Record>,
    /// If the execution is encrypted, its values are readable once this is
    /// there, see [`open`](crate::codec::open).
    pub(crate) seal: Option<Seal>,
    /// When it started, was last written, and ended.
    pub(crate) times: (Time, Time, Option<Time>),
}

impl Loaded {
    /// Whether it has undone what it did, so that it can begin again. After an
    /// answer that came too late nobody knows that.
    pub(crate) fn may_be_done_again(&self) -> bool {
        let leaves_something = |record: &Record| match record {
            Record::Late { undo, answer, .. } => {
                !undo && matches!(answer.as_str(), "succeeded" | "unknown")
            }
            _ => false,
        };
        matches!(self.head.phase, Phase::Failed | Phase::Cancelled)
            && !self.records.iter().any(leaves_something)
    }
}

/// An execution with a definition that no runner has.
pub struct Stranger<H> {
    pub(crate) loaded: Loaded,
    pub(crate) hold: H,
    /// Whether the definition of the one who asked was offered later.
    pub(crate) is_later: bool,
}

/// The answer to a sign of life.
#[derive(Clone, Debug)]
pub struct Beat {
    pub(crate) now: Time,
    /// The executions that belong to the runner, and their revisions.
    pub(crate) owned: Vec<(String, u64)>,
    pub(crate) mode: Mode,
}

/// What a store hears.
#[derive(Clone, Debug)]
pub enum Changed {
    /// An execution was written.
    One {
        id: Arc<str>,
        revision: u64,
        calls: Call,
    },
    /// It did not hear until now, or the mode has changed: there may be
    /// anything.
    Anything,
}

pub(crate) type Changes = broadcast::Receiver<Changed>;

/// What became of a write.
pub enum Appended<H> {
    Written,
    /// Another write came first. The transaction is still open.
    Changed(Option<H>),
    /// The database refused, and the transaction is rolled back.
    RolledBack {
        /// The kind of error, for people.
        code: String,
        /// It came into the way of another transaction and may be tried again.
        conflict: bool,
    },
    /// The step ended the transaction it was lent. What it did may be there.
    Escaped,
    /// It was the start of an execution, and the store takes no new ones. There
    /// may be one with this id.
    NotAccepting,
    /// The same, because it takes only encrypted ones.
    NotSealed,
}

/// What a store asks of those who use it.
#[derive(Clone)]
pub struct Rules {
    pub(crate) codec: Option<Arc<dyn Codec>>,
    /// Whoever has no tenant has to say so.
    pub(crate) by_tenant: bool,
    /// The largest value, in bytes.
    pub(crate) value_limit: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            codec: None,
            by_tenant: false,
            value_limit: 1 << 20,
        }
    }
}

/// Writes a change, encrypted if the execution is. A store never sees a value of
/// such an execution.
pub(crate) async fn write<S: Store>(
    store: &S,
    hold: Option<S::Hold>,
    change: &Change,
) -> Result<Appended<S::Hold>> {
    store.append(hold, &change.sealed()).await
}

/// Reads the journal with the definitions it was written with, and makes its
/// values readable.
pub(crate) async fn read<S: Store>(
    store: &S,
    mut hold: Option<&mut S::Hold>,
    loaded: &mut Loaded,
) -> Result<Folded> {
    crate::codec::open(store, loaded, None).await?;
    let mut plans = HashMap::new();
    for record in &loaded.records {
        if let Record::Started(Started { plan, .. }) | Record::Adopted { plan, .. } = record
            && let Some(found) = store.plan(hold.as_deref_mut(), plan).await?
        {
            plans.insert(plan.clone(), found);
        }
    }
    let attempts = loaded.head.positions.iter();
    let attempts = attempts
        .map(|(step, position)| (step.clone(), position.attempt))
        .collect();
    State::fold(|plan| plans.get(plan).cloned(), &loaded.records, &attempts).map_err(|unfit| {
        match unfit.step.as_str() {
            "" => StoreError::Corrupt(unfit.why),
            step => StoreError::Corrupt(format!("{step}: {}", unfit.why)),
        }
    })
}

/// How the executions that somebody waits for ended, by their ids.
#[derive(Debug, Default)]
pub(crate) struct Ends(pub(crate) HashMap<String, End>);

/// The end of an execution as it is stored.
#[derive(Debug)]
pub struct Ended {
    pub(crate) id: String,
    /// Its random key.
    pub(crate) key: String,
    /// The number of the record.
    pub(crate) number: u64,
    pub(crate) record: Record,
}

/// An execution whose trouble nobody has told of yet.
#[derive(Clone, Debug)]
pub struct Troubled {
    pub(crate) id: String,
    /// How often there was trouble.
    pub(crate) number: u64,
}

/// How many ids are read at once.
pub(crate) const PAGE: usize = 1_000;

pub(crate) mod backend {
    use super::*;

    /// What the runner and the client need. Correctness rests on
    /// [`append`](Self::append) alone; the rest decides who moves first.
    pub trait Backend: Clone + Send + Sync + 'static {
        /// A transaction that a write can be a part of. It is rolled back if it
        /// is dropped.
        type Hold: Send + 'static;

        /// What gets a transaction back that was lent to a step, or `Infallible`
        /// for a store without: that one needs none of the functions about it,
        /// down to [`cut_off`](Self::cut_off). If it is
        /// dropped before, the connection is cut: nobody knows what the step
        /// left there.
        type Lent: Send + 'static;

        /// Writes a change, in `hold` if there is one, and commits. What is to be
        /// encrypted is so already, see [`write`](super::write). Only the
        /// start of an execution that no step has started depends on the mode of
        /// the store.
        fn append(
            &self,
            hold: Option<Self::Hold>,
            change: &Change,
        ) -> impl Future<Output = Result<Appended<Self::Hold>>> + Send;

        /// Whether steps can have a transaction.
        fn lends(&self) -> bool {
            false
        }

        /// Opens a transaction for a step. The database ends it if nothing
        /// happens in it for `limit` and the time the store has to answer.
        fn lend(
            &self,
            _limit: Duration,
        ) -> impl Future<Output = Result<(Work, Self::Lent)>> + Send {
            async { unreachable!("a runner with such a step cannot be made") }
        }

        /// The transaction, if the step has let go of it.
        fn back(&self, lent: Self::Lent) -> Result<Self::Hold, Self::Lent> {
            Err(lent)
        }

        /// Rolls back what a step did. False if the step had ended the
        /// transaction itself, so that what it did may be there. An error means
        /// that the connection was lost before.
        fn roll_back(&self, hold: Self::Hold) -> impl Future<Output = Result<bool>> + Send {
            drop(hold);
            async { Ok(true) }
        }

        /// Cuts the connection of a step that did not end as it should. False
        /// means the same as for [`roll_back`](Self::roll_back).
        fn cut_off(&self, lent: Self::Lent) -> impl Future<Output = Result<bool>> + Send {
            drop(lent);
            async { Ok(true) }
        }

        /// Whether this write is in the journal.
        fn is_written(&self, id: &str, write: Uuid) -> impl Future<Output = Result<bool>> + Send;

        fn load(
            &self,
            hold: Option<&mut Self::Hold>,
            id: &str,
        ) -> impl Future<Output = Result<Option<Loaded>>> + Send;

        /// How these executions ended. Those that have not are left out.
        fn ends(
            &self,
            hold: Option<&mut Self::Hold>,
            ids: &[String],
        ) -> impl Future<Output = Result<Vec<Ended>>> + Send;

        /// A definition that was ever offered.
        fn plan(
            &self,
            hold: Option<&mut Self::Hold>,
            fingerprint: &str,
        ) -> impl Future<Output = Result<Option<Arc<Plan>>>> + Send;

        /// Makes a runner known, with the definitions it has and the
        /// fingerprints of its schedules.
        fn register(
            &self,
            runner: Uuid,
            name: &str,
            plans: &[Arc<Plan>],
            schedules: &[String],
        ) -> impl Future<Output = Result<()>> + Send;

        /// A sign of life; nothing if the runner is not known any more.
        fn beat(&self, runner: Uuid) -> impl Future<Output = Result<Option<Beat>>> + Send;

        /// The runners with a sign of life within `dead_after`, by their names.
        fn runners(&self, dead_after: Duration) -> impl Future<Output = Result<Vec<Sign>>> + Send;

        /// The runner ends.
        fn leave(&self, runner: Uuid) -> impl Future<Output = Result<()>> + Send;

        /// An execution this runner can go on with and that belongs to nobody,
        /// or to a runner without a sign of life for `dead_after`. It belongs
        /// to nobody else while the hold lives, and to the runner with its
        /// first write. None of `except`, and none at all from a store that is
        /// stopped.
        fn claim(
            &self,
            runner: Uuid,
            dead_after: Duration,
            except: &[String],
        ) -> impl Future<Output = Result<Option<(Loaded, Self::Hold)>>> + Send;

        /// The same for an execution whose definition no living runner has, and
        /// this one has another definition of that workflow. A definition that
        /// was offered later can take it over. If this one was not, that is so
        /// only once nobody has cared for the execution for `ignored_for`.
        fn claim_stranger(
            &self,
            runner: Uuid,
            dead_after: Duration,
            ignored_for: Duration,
            except: &[String],
        ) -> impl Future<Output = Result<Option<Stranger<Self::Hold>>>> + Send;

        /// Offers a definition now, even if it is known: from here on it is the
        /// latest of its workflow.
        fn prefer(&self, plan: &Arc<Plan>) -> impl Future<Output = Result<()>> + Send;

        /// Whether the first definition was offered later than the second one, or
        /// never yet.
        fn is_later(
            &self,
            fingerprint: &str,
            than: &str,
        ) -> impl Future<Output = Result<bool>> + Send;

        /// The executions of a tenant, or of all, that a filter lets through, in
        /// the order of their ids.
        fn list(
            &self,
            filter: &Filter,
            tenant: Option<&str>,
        ) -> impl Future<Output = Result<Vec<Summary>>> + Send;

        /// When each record of an execution was written.
        fn times(&self, id: &str) -> impl Future<Output = Result<Vec<i64>>> + Send;

        /// What the store takes.
        fn mode(&self) -> impl Future<Output = Result<Setting>> + Send;

        /// Changes it. When this returns, every start that was decided before
        /// is in the store. False if one of them did not end in time; then
        /// nothing has changed.
        fn set_mode(
            &self,
            mode: Mode,
            by: &Actor,
            reason: &str,
        ) -> impl Future<Output = Result<bool>> + Send;

        /// Hears of changes. It may miss some: whoever waits looks again from
        /// time to time.
        fn changes(&self) -> Changes;

        /// From now on every execution that is started has to be encrypted,
        /// unless a step waits for it. The same promise as for
        /// [`set_mode`](Self::set_mode).
        fn require_encryption(&self) -> impl Future<Output = Result<bool>> + Send;

        /// Some executions with trouble since `workflow` was offered for the
        /// first time that nobody has told of, in the order of their ids after
        /// this one.
        fn troubled(
            &self,
            workflow: &str,
            after: &str,
        ) -> impl Future<Output = Result<Vec<Troubled>>> + Send;

        /// Deletes some executions of a workflow that ended so long ago, in the
        /// order of their ids after this one, together with all that were
        /// started for their steps. Gives the last id it has looked at and how
        /// many are gone, or nothing if there are no more.
        ///
        /// One that is waited for by an execution that is still there stays, and
        /// so does one with an answer that came too late, and whatever belongs
        /// together with one of these.
        fn purge(
            &self,
            workflow: &str,
            older_than: Duration,
            tenant: Option<&str>,
            after: &str,
        ) -> impl Future<Output = Result<Option<(String, u64)>>> + Send;

        /// All schedules, by their names.
        fn schedules(
            &self,
            dead_after: Duration,
        ) -> impl Future<Output = Result<Vec<Entry>>> + Send;

        /// Creates or changes a schedule. False if it is not as it was, or
        /// somebody holds it.
        fn set_schedule(&self, advance: &Advance) -> impl Future<Output = Result<bool>> + Send;

        /// Holds a schedule for this reason, or lets it go: then a runner has to
        /// find its next time. False if there is none.
        fn hold_schedule(
            &self,
            name: &str,
            by: &Actor,
            reason: Option<&str>,
        ) -> impl Future<Output = Result<bool>> + Send;

        /// Deletes a schedule whose rule no living runner has. False if there is
        /// no such one.
        fn delete_schedule(
            &self,
            name: &str,
            dead_after: Duration,
        ) -> impl Future<Output = Result<bool>> + Send;

        fn rules(&self) -> &Rules;

        /// For tests: the clock goes on to this time, in milliseconds since 1970,
        /// if it is one that can.
        #[cfg(any(test, feature = "testing"))]
        fn skip_to(&self, _time: i64) {}

        fn value_limit(&self) -> usize {
            self.rules().value_limit
        }
    }
}
