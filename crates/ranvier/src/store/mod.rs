//! Where the journals are.

mod memory;

pub use memory::MemoryStore;

use crate::json::Json;
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Started, Time};
use crate::machine::state::{Folded, State};
use crate::machine::view::Phase;
use serde::{Deserialize, Serialize};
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
    /// The database could not be reached. The cause is in the log only: it may
    /// contain addresses and names.
    Unavailable,
    /// The journal does not fit its definition: something else wrote to it.
    Corrupt(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("there is no execution with this id"),
            Self::Unavailable => f.write_str("the store cannot be reached"),
            Self::Corrupt(why) => write!(f, "the journal cannot be read: {why}"),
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
#[derive(Clone, Debug, PartialEq)]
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
    pub(crate) head: Head,
    /// The definition, for the first write, which expects revision 0. Its first
    /// record is the start.
    pub(crate) birth: Option<Arc<Plan>>,
}

/// An execution as it was read.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub(crate) id: String,
    pub(crate) revision: u64,
    pub(crate) workflow: String,
    pub(crate) head: Head,
    pub(crate) records: Vec<Record>,
}

/// The answer to a sign of life.
#[derive(Clone, Debug)]
pub struct Beat {
    pub(crate) now: Time,
    /// The executions that belong to the runner, and their revisions.
    pub(crate) owned: Vec<(String, u64)>,
}

/// An execution was written.
#[derive(Clone, Debug)]
pub struct Changed {
    pub(crate) id: Arc<str>,
    pub(crate) revision: u64,
}

pub(crate) type Changes = broadcast::Receiver<Changed>;

/// Reads the journal with the definitions it was written with.
pub(crate) async fn read<S: Store>(store: &S, loaded: &Loaded) -> Result<Folded> {
    let mut plans = HashMap::new();
    for record in &loaded.records {
        if let Record::Started(Started { plan, .. }) | Record::Adopted { plan } = record
            && let Some(found) = store.plan(plan).await?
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
            "" => StoreError::Corrupt(unfit.why.to_string()),
            step => StoreError::Corrupt(format!("{step}: {}", unfit.why)),
        }
    })
}

pub(crate) const VALUE_LIMIT: usize = 1 << 20;

pub(crate) mod backend {
    use super::*;

    /// What the runner and the client need. Correctness rests on
    /// [`append`](Self::append) alone; the rest decides who moves first.
    pub trait Backend: Clone + Send + Sync + 'static {
        /// A transaction that a write can be a part of.
        type Hold: Send + 'static;

        /// Writes a change, in `hold` if there is one, and commits. If another
        /// write came first nothing is written and the transaction comes back,
        /// still open.
        fn append(
            &self,
            hold: Option<Self::Hold>,
            change: &Change,
        ) -> impl Future<Output = Result<Result<(), Option<Self::Hold>>>> + Send;

        /// Whether this write is in the journal.
        fn is_written(&self, id: &str, write: Uuid) -> impl Future<Output = Result<bool>> + Send;

        fn load(
            &self,
            hold: Option<&mut Self::Hold>,
            id: &str,
        ) -> impl Future<Output = Result<Option<Loaded>>> + Send;

        /// A definition that was ever offered.
        fn plan(&self, fingerprint: &str)
        -> impl Future<Output = Result<Option<Arc<Plan>>>> + Send;

        /// Makes a runner known, with the definitions it has.
        fn register(
            &self,
            runner: Uuid,
            name: &str,
            plans: &[Arc<Plan>],
        ) -> impl Future<Output = Result<()>> + Send;

        /// A sign of life; nothing if the runner is not known any more.
        fn beat(&self, runner: Uuid) -> impl Future<Output = Result<Option<Beat>>> + Send;

        /// The runner ends.
        fn leave(&self, runner: Uuid) -> impl Future<Output = Result<()>> + Send;

        /// An execution this runner can go on with and that belongs to nobody,
        /// or to a runner without a sign of life for `dead_after`. It belongs
        /// to nobody else while the hold lives, and to the runner with its
        /// first write.
        fn claim(
            &self,
            runner: Uuid,
            dead_after: Duration,
        ) -> impl Future<Output = Result<Option<(Loaded, Self::Hold)>>> + Send;

        /// Hears of changes. It may miss some: whoever waits looks again from
        /// time to time.
        fn changes(&self) -> Changes;

        /// The largest value, in bytes.
        fn value_limit(&self) -> usize;
    }
}
