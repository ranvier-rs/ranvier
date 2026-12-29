//! What people decide about executions that wait for them.

#[cfg(test)]
pub(crate) mod tests;

use crate::caller::{Actor, Caller};
use crate::client::{Client, StartError};
use crate::codec;
use crate::flow::cut;
use crate::json::Json;
use crate::machine::decide::Said;
use crate::machine::plan::{Kind, is_id};
use crate::machine::record::{self, Deed, End, Record, Time, first_given};
use crate::machine::state::{Done, Folded};
use crate::machine::view::Phase;
use crate::store::{self, Appended, Call, Change, Head, Loaded, Store, StoreError, read};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// What a person says about a step that waits, or about its undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Decision {
    /// It happened, with this result. An undo has none.
    Happened(Value),
    /// It did not happen. For a step this is the same as a refusal. For an undo
    /// it means that the step is left as it is.
    DidNotHappen,
    /// It is to be done again.
    RunAgain,
}

/// What a person does about an execution.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Action {
    /// Decides about a step that waits. A value that a person has given can be
    /// given again, as long as nothing has used it.
    Settle {
        /// The address of the step.
        step: String,
        /// What happened.
        decision: Decision,
    },
    /// Ends an execution as it is, if nothing in it goes on without a person.
    /// Nothing is undone. This does not need its definition or its values.
    Close,
    /// Starts another execution with the input of this one, which has failed or
    /// was cancelled, see [`Client::restart`]. Whoever does this is not asked
    /// whether they may start the workflow.
    Restart {
        /// The id of the new one.
        new_id: String,
    },
    /// Agrees with the action that was proposed.
    Approve,
    /// Does not agree with it, or takes it back. An automated tool takes back
    /// only its own.
    Reject,
}

/// What became of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Acted {
    /// It is in the journal, and what follows from it follows.
    #[non_exhaustive]
    Applied {
        /// The revision with it.
        revision: u64,
    },
    /// Another person has to approve this revision.
    #[non_exhaustive]
    Proposed {
        /// The revision with the proposal.
        revision: u64,
    },
}

/// Why nothing was done.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ActError {
    /// The execution has changed since the revision that was looked at.
    #[non_exhaustive]
    Stale {
        /// The revision it has now.
        revision: u64,
    },
    /// This cannot be done with the execution as it is.
    NotApplicable(String),
    /// Not by this caller: whoever proposes something does not approve it, and
    /// neither does an automated tool.
    Forbidden,
    /// Something else is in the way for the moment. Nothing was changed, and the
    /// same call may work later.
    Busy,
    /// The store did not answer, or there is no such execution.
    Store(StoreError),
}

impl fmt::Display for ActError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale { revision } => write!(f, "the execution has the revision {revision} now"),
            Self::NotApplicable(why) => f.write_str(why),
            Self::Forbidden => f.write_str("another person has to do this"),
            Self::Busy => f.write_str("something else is in the way for the moment"),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ActError {}

impl From<StartError> for ActError {
    fn from(error: StartError) -> Self {
        match error {
            StartError::Store(error) => Self::Store(error),
            error => Self::NotApplicable(error.to_string()),
        }
    }
}

impl From<StoreError> for ActError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Whether a person has given the step its value, and nothing has used it yet.
pub(crate) fn is_given(records: &[Record], step: &str) -> bool {
    first_given(records, step).is_some()
}

/// What follows from what a person says about a step: whether it is about the
/// undo, and the decision to write.
pub(crate) fn settled(
    folded: &Folded,
    records: &[Record],
    step: &str,
    said: Said,
) -> Result<(bool, record::Decision), &'static str> {
    match said {
        Said::Happened(value) if is_given(records, step) => {
            Ok((false, record::Decision::Happened { value: Some(value) }))
        }
        said => folded.state.settle(&folded.plan, step, said),
    }
}

/// Whether the decision is to do a step or an undo again that may be done again
/// without asking anybody: it may happen twice, or it was rolled back. A
/// transaction that ended itself was not.
pub(crate) fn may_run_again(
    folded: &Folded,
    step: &str,
    undo: bool,
    decision: &record::Decision,
) -> bool {
    let Folded { plan, state, .. } = folded;
    let is_again = matches!(decision, record::Decision::RunAgain { .. });
    let Some(at) = state.at(plan, step).filter(|_| is_again) else {
        return false;
    };
    let lane = state.lane(plan, &at.path).1;
    if undo {
        let Some(Done::Step { undo, .. }) = lane.done.get(at.node) else {
            return false;
        };
        return !undo.unsure && undo.kind.is_some_and(|kind| kind.may_repeat());
    }
    match lane.now.kind {
        Some(Kind::Tx | Kind::Rounds) => !lane.now.unsure,
        kind => kind == Some(Kind::Repeatable),
    }
}

pub(crate) fn idempotency_key(folded: &Folded, step: &str, undo: bool) -> Option<String> {
    let Folded { plan, state, .. } = folded;
    let at = state.at(plan, step)?;
    let lane = state.lane(plan, &at.path).1;
    match lane.done.get(at.node) {
        Some(Done::Step { undo: begun, .. }) if undo => begun.key.clone(),
        Some(_) => None,
        None => lane.now.key.clone(),
    }
}

/// A proposal as people see it.
pub(crate) fn shown(deed: &Deed) -> Action {
    match deed {
        Deed::Settle { step, decision, .. } => Action::Settle {
            step: step.clone(),
            decision: match decision {
                record::Decision::Happened { value } => {
                    let value = value.as_ref().map(Json::read);
                    Decision::Happened(value.and_then(Result::ok).unwrap_or_default())
                }
                record::Decision::DidNotHappen { .. } => Decision::DidNotHappen,
                record::Decision::RunAgain { .. } => Decision::RunAgain,
            },
        },
        Deed::Close => Action::Close,
        Deed::Restart { id } => Action::Restart { new_id: id.clone() },
    }
}

impl Head {
    /// Whether nothing goes on without a person. That is known without the
    /// definition and the values.
    pub(crate) fn may_close(&self) -> bool {
        self.phase == Phase::Held && self.stands && self.owner.is_none()
    }
}

pub(crate) fn not_applicable(why: &str) -> ActError {
    ActError::NotApplicable(why.to_owned())
}

/// The reason, if there is one.
pub(crate) fn given(reason: &str) -> Result<String, ActError> {
    let reason = cut(reason.trim().to_owned());
    if reason.is_empty() {
        return Err(not_applicable("this needs a reason"));
    }
    Ok(reason)
}

impl<S: Store> Client<S> {
    /// Writes what a person decided. `revision` is the one they looked at, see
    /// [`explain`](Self::explain), and `reason` is for whoever reads the journal
    /// later: only [`Approve`](Action::Approve) and [`Reject`](Action::Reject)
    /// can do without.
    ///
    /// What could leave an effect behind or repeat one is only proposed: it is
    /// done when another person sends [`Action::Approve`] for the revision with
    /// the proposal. If anything else is written in between, the proposal is
    /// void. An automated tool can only propose.
    ///
    /// # Errors
    ///
    /// See [`ActError`].
    pub async fn act(
        &self,
        id: &str,
        revision: u64,
        action: Action,
        reason: &str,
    ) -> Result<Acted, ActError> {
        let mut loaded = self.find(id).await?;
        if loaded.revision != revision {
            let revision = loaded.revision;
            return Err(ActError::Stale { revision });
        }
        let by = self.caller.actor();
        if !matches!(action, Action::Approve | Action::Reject) {
            let reason = given(reason)?;
            let (what, needs_approval) = self.deed(&mut loaded, action).await?;
            if !by.agent && !needs_approval {
                return self.carry_out(loaded, what, by, reason, None).await;
            }
            let record = Record::Proposed { what, by, reason };
            // Nothing changes for the execution.
            let change = Change::of(loaded, vec![record], Call::Nobody);
            let revision = self.decide(change).await?;
            return Ok(Acted::Proposed { revision });
        }
        let is_settle = |record: &Record| match record {
            Record::Proposed { what, .. } => matches!(what, Deed::Settle { .. }),
            _ => false,
        };
        if action == Action::Approve && loaded.records.last().is_some_and(is_settle) {
            // Nobody approves a value that nobody can show them.
            codec::open(&self.store, &mut loaded, None).await?;
        }
        let Some(Record::Proposed {
            what,
            by: proposer,
            reason: why,
        }) = loaded.records.last().cloned()
        else {
            return Err(not_applicable("nothing waits for approval"));
        };
        if action == Action::Approve {
            if !self.caller.may_approve(&proposer) {
                return Err(ActError::Forbidden);
            }
            return self.carry_out(loaded, what, proposer, why, Some(by)).await;
        }
        if by.agent && by != proposer {
            return Err(ActError::Forbidden);
        }
        let reason = cut(reason.trim().to_owned());
        let record = Record::Rejected { by, reason };
        let change = Change::of(loaded, vec![record], Call::Nobody);
        let revision = self.decide(change).await?;
        Ok(Acted::Applied { revision })
    }

    /// What is to be done, if it can be, and whether that needs another person.
    async fn deed(&self, loaded: &mut Loaded, action: Action) -> Result<(Deed, bool), ActError> {
        match action {
            Action::Settle { step, decision } => {
                let folded = read(&self.store, None, loaded).await?;
                let said = self.said(&decision)?;
                let settled = settled(&folded, &loaded.records, &step, said);
                let (undo, decision) = settled.map_err(not_applicable)?;
                let needs_approval = !may_run_again(&folded, &step, undo, &decision);
                let deed = Deed::Settle {
                    step,
                    undo,
                    decision,
                };
                Ok((deed, needs_approval))
            }
            Action::Close if loaded.head.may_close() => Ok((Deed::Close, true)),
            Action::Close => Err(not_applicable("it does not wait for a person")),
            Action::Restart { .. } if !loaded.may_be_done_again() => {
                Err(StartError::NotApplicable.into())
            }
            Action::Restart { new_id } if is_id(&new_id) => {
                Ok((Deed::Restart { id: new_id }, false))
            }
            Action::Restart { .. } => Err(StartError::BadId.into()),
            Action::Approve | Action::Reject => unreachable!("they are about a proposal"),
        }
    }

    async fn carry_out(
        &self,
        mut loaded: Loaded,
        what: Deed,
        by: Actor,
        reason: String,
        approved_by: Option<Actor>,
    ) -> Result<Acted, ActError> {
        let change = match what {
            Deed::Settle {
                step,
                undo,
                decision,
            } => {
                let record = Record::Settled {
                    step,
                    undo,
                    decision,
                    by,
                    reason,
                    approved_by,
                };
                let mut change = Change::of(loaded, vec![record], Call::Runners);
                change.head.wake_at = Some(Time::AT_ONCE);
                change.head.stands = false;
                change
            }
            Deed::Close => {
                let parent = match loaded.records.first() {
                    Some(Record::Started(started)) => started.parent.clone(),
                    _ => None,
                };
                let head = Head {
                    phase: Phase::Closed,
                    step: None,
                    reason: Some(reason.clone()),
                    wake_at: None,
                    ..loaded.head.clone()
                };
                let end = End::Closed {
                    by,
                    reason,
                    approved_by,
                };
                Change {
                    head,
                    wakes: parent,
                    ..Change::of(loaded, vec![Record::Ended(end)], Call::Waiters)
                }
            }
            Deed::Restart { id: new_id } => {
                let folded = read(&self.store, None, &mut loaded).await?;
                if folded.plan.stream().is_some() {
                    return Err(StartError::NotApplicable.into()); // For whom?
                }
                let mut again = self.clone();
                if approved_by.is_some() {
                    again.caller = Caller::of(by);
                }
                again.caller.tenant = folded.started.caller.tenant;
                let input = folded.state.root.input;
                let new = again.prepare_json(&folded.plan, &new_id, input).await?;
                let (id, before) = (loaded.id.clone(), loaded.revision);
                let started = again.start_again(loaded, new, approved_by).await;
                let revision = self.find(&id).await?.revision;
                return match started {
                    Ok(_) => Ok(Acted::Applied { revision }),
                    Err(_) if revision != before => Err(ActError::Stale { revision }),
                    Err(error) => Err(error.into()),
                };
            }
        };
        let revision = self.decide(change).await?;
        Ok(Acted::Applied { revision })
    }

    fn said(&self, decision: &Decision) -> Result<Said, ActError> {
        Ok(match decision {
            Decision::Happened(value) => {
                let value = Json::of(value).map_err(|_| "the value cannot be written as JSON");
                let value = value.and_then(|value| {
                    let fits = value.text().len() <= self.store.value_limit();
                    fits.then_some(value).ok_or("the value is too large")
                });
                Said::Happened(value.map_err(not_applicable)?)
            }
            Decision::DidNotHappen => Said::DidNotHappen,
            Decision::RunAgain => Said::RunAgain,
        })
    }

    /// Writes it; the new revision.
    async fn decide(&self, change: Change) -> Result<u64, ActError> {
        match store::write(&self.store, None, &change).await? {
            Appended::Written => Ok(change.expect + 1),
            Appended::Changed(_) => {
                let revision = self.find(&change.id).await?.revision;
                Err(ActError::Stale { revision })
            }
            Appended::RolledBack { .. }
            | Appended::Escaped
            | Appended::NotAccepting
            | Appended::NotSealed => Err(ActError::Store(StoreError::Unavailable)),
        }
    }
}
