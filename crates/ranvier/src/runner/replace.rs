//! Other definitions while a runner runs, and executions that began with
//! others.

use super::{Flows, READ_AGAIN, Read, Shared, locked};
use crate::check::{Misfits, Unfit, look};
use crate::flow::{StreamWorkflow, Workflow};
use crate::machine::adopt::Misfit;
use crate::machine::plan::Plan;
use crate::machine::record::Record;
use crate::store::{Loaded, Result, Store, StoreError, read};
use crate::upgrade::{Known, TakenOver, take_over};
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// How long an execution whose definition nobody has is left alone, before a
/// runner whose own one is not later says so in its row. A process that starts
/// again is back by then.
const IGNORED_FOR: Duration = READ_AGAIN;

/// Changes a runner while it runs. It is cheap to clone.
pub struct Handle<S, A> {
    pub(super) shared: Arc<Shared<S, A>>,
}

impl<S, A> Clone for Handle<S, A> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

impl<S, A> fmt::Debug for Handle<S, A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Handle")
    }
}

/// Why a definition was not replaced. The runner goes on with the one it has.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplaceError {
    /// The runner has no workflow with this name.
    Unknown,
    /// These executions could not go on with it.
    Unfit(Vec<Unfit>),
    /// The store did not answer.
    Store(StoreError),
}

impl fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("the runner has no workflow with this name"),
            Self::Unfit(all) => {
                write!(f, "{} executions could not go on with it", all.len())?;
                all.first().map_or(Ok(()), |unfit| write!(f, ": {unfit}"))
            }
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReplaceError {}

impl From<StoreError> for ReplaceError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl<S: Store, A: Send + Sync + 'static> Handle<S, A> {
    #[cfg(feature = "http")]
    pub(crate) fn is_alive(&self) -> bool {
        self.shared.is_alive()
    }

    /// Which executions that have not ended could not go on with the definitions
    /// that this runner has now, see [`Client::check`](crate::Client::check). It
    /// asks for all tenants.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn check(&self) -> Result<Misfits> {
        let flows = locked(&self.shared.flows).clone();
        look(&self.shared.store, &flows, None, None).await
    }

    /// How many executions run at the same time from now on. If there are more,
    /// they go on.
    pub fn concurrency(&self, limit: usize) {
        self.shared.set_concurrency(limit);
    }

    /// Goes on with this definition instead of the one with the same name, in
    /// this runner only.
    ///
    /// Other retries and time limits, or other code for the same steps, hold for
    /// every attempt that begins from now on, also in executions that run. The
    /// time of an attempt that is planned already does not change.
    ///
    /// With other steps this is the same as a deployment. If an execution that
    /// has not ended cannot go on with the new definition, nothing changes.
    /// Otherwise the attempts that are under way end with the old one, and the
    /// executions go on with the new one once no runner has the old one any
    /// more. If such an attempt ends in a way that the new one has no place for,
    /// its execution goes on with the old one here, as long as this runner runs.
    ///
    /// As with a deployment, what went on with the new definition does not go
    /// back by itself: if the process starts again with the old one, see
    /// [`Client::prefer`](crate::Client::prefer).
    ///
    /// # Errors
    ///
    /// See [`ReplaceError`].
    ///
    /// # Panics
    ///
    /// As [`Runner::new`](super::Runner::new).
    pub async fn replace<I, O>(&self, workflow: &Workflow<A, I, O>) -> Result<(), ReplaceError> {
        self.exchange(workflow.known()).await
    }

    /// The same for a workflow with a step that hands out items. A stream that
    /// has begun ends with the old definition.
    ///
    /// # Errors
    ///
    /// See [`ReplaceError`].
    pub async fn replace_stream<I, T, O>(
        &self,
        workflow: &StreamWorkflow<A, I, T, O>,
    ) -> Result<(), ReplaceError> {
        self.exchange(workflow.0.known()).await
    }

    async fn exchange(&self, new: Known<A>) -> Result<(), ReplaceError> {
        let shared = &self.shared;
        super::check_store(&shared.store, &new.plan);
        let _one = shared.replacing.lock().await;
        let old = shared.named(&new.plan.name).ok_or(ReplaceError::Unknown)?;
        if old.plan.fingerprint() == new.plan.fingerprint() {
            shared.exchange(&old.plan, new);
        } else {
            // The one before has to be there, or it would be the later one.
            if !shared.is_registered.load(Ordering::SeqCst) {
                shared.register().await?;
            }
            // From here on nothing begins with the old one, so that what is
            // looked at stays as it is.
            let mut trial = Trial {
                shared,
                before: Some(shared.exchange(&old.plan, new.clone())),
            };
            let flows = Flows::new().with_known(new.clone());
            let name = Some(&*new.plan.name);
            let misfits = look(&shared.store, &flows, name, None).await?;
            if !misfits.unfit.is_empty() {
                return Err(ReplaceError::Unfit(misfits.unfit));
            }
            shared.store.prefer(&new.plan).await?;
            shared.register().await?;
            trial.before = None;
        }
        let longest = locked(&shared.flows).longest_effect();
        let grace = *locked(&shared.grace);
        if grace < longest {
            super::warn_of(grace, longest);
        }
        shared.strangers.notify_one();
        Ok(())
    }
}

/// Puts the definitions of before back, unless the new one is to stay. The
/// caller may stop waiting at any time.
struct Trial<'a, S, A> {
    shared: &'a Shared<S, A>,
    before: Option<Flows<A>>,
}

impl<S, A> Drop for Trial<'_, S, A> {
    fn drop(&mut self) {
        if let Some(before) = self.before.take() {
            *locked(&self.shared.flows) = before;
            self.shared.exchanges.fetch_add(1, Ordering::SeqCst);
            // The row may have the new one.
            self.shared.is_registered.store(false, Ordering::SeqCst);
            self.shared.strangers.notify_one();
        }
    }
}

impl<S, A> Shared<S, A> {
    /// Gives back what there was before.
    fn exchange(&self, old: &Plan, new: Known<A>) -> Flows<A> {
        let before = locked(&self.flows).exchange(old, new);
        self.exchanges.fetch_add(1, Ordering::SeqCst);
        before
    }
}

/// An execution that this runner is to go on with.
pub(super) struct Claimed<S: Store> {
    pub(super) loaded: Loaded,
    pub(super) hold: Option<S::Hold>,
    /// Nothing if this runner has its definition. Otherwise whether that of the
    /// same name was offered later.
    pub(super) is_later: Option<bool>,
}

impl<S: Store, A> Shared<S, A> {
    /// The next one with a definition of this runner, or with another one.
    pub(super) async fn claim(
        &self,
        strangers: bool,
        except: &[String],
    ) -> Result<Option<Claimed<S>>> {
        let store = &self.store;
        if strangers {
            let found = store.claim_stranger(self.id, super::DEAD_AFTER, IGNORED_FOR, except);
            return Ok(found.await?.map(|found| Claimed {
                loaded: found.loaded,
                hold: Some(found.hold),
                is_later: Some(found.is_later),
            }));
        }
        let found = store.claim(self.id, super::DEAD_AFTER, except).await?;
        Ok(found.map(|(loaded, hold)| Claimed {
            loaded,
            hold: Some(hold),
            is_later: None,
        }))
    }

    /// The execution with the definition of this runner, and what is to be
    /// written first. An error with a [`Misfit`] is for its row.
    pub(super) async fn read_claimed(
        &self,
        claimed: &mut Claimed<S>,
    ) -> Result<Result<(Read<A>, Option<Record>), Misfit>> {
        let Claimed {
            loaded,
            hold,
            is_later,
        } = claimed;
        let Some(is_later) = *is_later else {
            return Ok(Ok((self.read(hold.as_mut(), loaded).await?, None)));
        };
        let mut folded = read(&self.store, hold.as_mut(), loaded).await?;
        let Some(known) = self.named(&loaded.workflow) else {
            return Err(StoreError::Corrupt("the row has another workflow".into()));
        };
        if !is_later {
            let why = "no runner has its definition, and the one of this build is not newer";
            return Ok(Err(Misfit::new("", why)));
        }
        let limit = self.store.value_limit();
        let taken = match take_over(&known, &folded, &loaded.head.positions, limit) {
            Ok(taken) => taken,
            Err(misfit) => return Ok(Err(misfit)),
        };
        let TakenOver {
            state,
            positions,
            record,
        } = taken;
        (folded.plan, folded.state) = (known.plan, state);
        loaded.head.positions = positions;
        let ends = self.ends(hold.as_mut(), &folded, loaded.seal.as_ref());
        let ends = ends.await?;
        Ok(Ok(((folded, ends, known.code), Some(record))))
    }
}
