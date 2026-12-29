//! What people decide about executions that wait for them.

#[cfg(test)]
mod tests;

use crate::caller::{Actor, Caller};
use crate::client::Client;
use crate::codec;
use crate::flow::cut;
use crate::json::Json;
use crate::machine::decide::Said;
use crate::machine::next::{Answer, next};
use crate::machine::plan::Kind;
use crate::machine::record::{self, Record, Time};
use crate::machine::state::{Done, Folded};
use crate::store::{Appended, Call, Change, Head, Loaded, Store, StoreError, read};
use serde::Serialize;
use serde_json::Value;
use std::fmt;

/// What a person says about a step that waits, or about its undo.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    /// It happened, with this result. An undo has none.
    Happened(Value),
    /// It did not happen. For a step this is the same as a refusal. For an undo
    /// it means that the step is left as it is.
    DidNotHappen,
    /// It is to be done again.
    RunAgain,
}

/// What a person does with an execution.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Action {
    /// Decides about a step that waits.
    Settle {
        /// The address of the step.
        step: String,
        /// What happened.
        decision: Decision,
    },
    /// Agrees with the action that was proposed.
    Approve,
}

/// What became of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Acted {
    /// It is in the journal, and the execution goes on from there.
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

impl From<StoreError> for ActError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Where an execution stands, and what can be done about it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Explanation {
    /// The execution itself.
    pub summary: Summary,
    /// What a person can decide now.
    pub offers: Vec<Offer>,
    /// The steps that wait for something else than a person.
    pub awaited: Vec<Awaited>,
    /// What waits for approval.
    pub proposal: Option<Proposal>,
    /// Why nobody can say more than the summary, if that is so: the values are
    /// encrypted with a key that this process does not have, or the journal
    /// cannot be read.
    pub unread: Option<String>,
}

/// One execution in a few words.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Summary {
    /// The id it was started with.
    pub id: String,
    /// The name of its workflow.
    pub workflow: String,
    /// `ready`, `running`, `waiting`, `paused`, `held`, `completed`, `failed`,
    /// `cancelled` or `closed`.
    pub state: String,
    /// The address of the step this is about.
    pub step: Option<String>,
    /// Why it does not go on.
    pub reason: Option<String>,
    /// Who started it.
    pub caller: Actor,
    /// The tenant it belongs to.
    pub tenant: Option<String>,
    /// How often it was written. An action names the revision it is about.
    pub revision: u64,
}

fn summary(loaded: &Loaded) -> Summary {
    let caller = match loaded.records.first() {
        Some(Record::Started(started)) => started.caller.clone(),
        _ => Caller::new(""),
    };
    Summary {
        id: loaded.id.clone(),
        workflow: loaded.workflow.clone(),
        state: loaded.head.phase.word().to_owned(),
        step: loaded.head.step.clone(),
        reason: loaded.head.reason.clone(),
        caller: caller.actor(),
        tenant: caller.tenant,
        revision: loaded.revision,
    }
}

/// A decision that is possible.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Offer {
    /// The address of the step.
    pub step: String,
    /// Why it waits.
    pub reason: String,
    /// `happened`, `did_not_happen` or `run_again`.
    pub decision: &'static str,
    /// Whether it is about the undo of the step.
    pub undo: bool,
    /// The key the step or the undo has given to whoever takes its effect: ask
    /// them with it what happened.
    pub idempotency_key: Option<String>,
    /// Whether another person has to approve it.
    pub needs_approval: bool,
}

/// A step that waits for a signal, a time or another execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Awaited {
    /// The address of the step.
    pub step: String,
    /// `signal`, `time` or `execution`.
    pub what: &'static str,
    /// When it is over, in milliseconds since 1970.
    pub until: Option<i64>,
    /// The id of the other execution. If that one waits for a person, its own
    /// explanation says why.
    pub execution: Option<String>,
}

fn awaited(folded: &Folded) -> Vec<Awaited> {
    let Folded { plan, state, .. } = folded;
    let of = |answer| match answer {
        Answer::Wait { at, until } => {
            let now = &state.lane(plan, &at.path).1.now;
            Some(Awaited {
                step: state.address(plan, &at),
                what: match now.kind {
                    Some(Kind::Signal) => "signal",
                    Some(Kind::Sleep) => "time",
                    _ => "execution",
                },
                until: until.map(|time| time.0),
                execution: now.child.clone(),
            })
        }
        _ => None,
    };
    next(plan, state).into_iter().filter_map(of).collect()
}

/// An action that waits for the approval of another person.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Proposal {
    /// What is to be done, with every value.
    pub action: Action,
    /// Who proposed it.
    pub by: Actor,
    /// Why.
    pub reason: String,
}

/// Whether the step or undo may be done again without asking anybody: it may
/// happen twice, or it was rolled back. A transaction that a step ended itself
/// was not.
fn may_run_again(folded: &Folded, step: &str, undo: bool) -> bool {
    let Folded { plan, state, .. } = folded;
    let Some(at) = state.at(plan, step) else {
        return false;
    };
    let lane = state.lane(plan, &at.path).1;
    if undo {
        let kind = match lane.done.get(at.node) {
            Some(Done::Step { undo, .. }) => undo.kind,
            _ => None,
        };
        return kind.is_some_and(|kind| kind.may_repeat());
    }
    match lane.now.kind {
        Some(Kind::Tx | Kind::Rounds) => !lane.now.unsure,
        kind => kind == Some(Kind::Repeatable),
    }
}

fn idempotency_key(folded: &Folded, step: &str, undo: bool) -> Option<String> {
    let Folded { plan, state, .. } = folded;
    let at = state.at(plan, step)?;
    let lane = state.lane(plan, &at.path).1;
    match lane.done.get(at.node) {
        Some(Done::Step { undo: begun, .. }) if undo => begun.key.clone(),
        _ if undo => None,
        _ => lane.now.key.clone(),
    }
}

fn shown(decision: &record::Decision) -> Decision {
    match decision {
        record::Decision::Happened { value } => {
            let value = value.as_ref().map(Json::read);
            Decision::Happened(value.and_then(Result::ok).unwrap_or_default())
        }
        record::Decision::DidNotHappen { .. } => Decision::DidNotHappen,
        record::Decision::RunAgain { .. } => Decision::RunAgain,
    }
}

impl<S: Store> Client<S> {
    /// Where an execution stands and what can be decided about it.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn explain(&self, id: &str) -> Result<Explanation, StoreError> {
        let mut loaded = self.find(id).await?;
        let mut explanation = Explanation {
            summary: summary(&loaded),
            offers: Vec::new(),
            awaited: Vec::new(),
            proposal: None,
            unread: None,
        };
        let folded = match read(&self.store, None, &mut loaded).await {
            Ok(folded) => folded,
            Err(StoreError::Unavailable) => return Err(StoreError::Unavailable),
            Err(error) => {
                explanation.unread = Some(error.to_string());
                return Ok(explanation);
            }
        };
        let mut offers = Vec::new();
        for waits in folded.state.view(&folded.plan).waits {
            for (decision, said) in [
                ("happened", Said::Happened(Json::null())),
                ("did_not_happen", Said::DidNotHappen),
                ("run_again", Said::RunAgain),
            ] {
                let again = said == Said::RunAgain;
                if let Ok((undo, _)) = folded.state.settle(&folded.plan, &waits.step, said) {
                    offers.push(Offer {
                        needs_approval: !(again && may_run_again(&folded, &waits.step, undo)),
                        idempotency_key: idempotency_key(&folded, &waits.step, undo),
                        step: waits.step.clone(),
                        reason: waits.reason.clone(),
                        decision,
                        undo,
                    });
                }
            }
        }
        let proposal = match loaded.records.last() {
            Some(Record::Proposed {
                step,
                decision,
                by,
                reason,
                ..
            }) => Some(Proposal {
                action: Action::Settle {
                    step: step.clone(),
                    decision: shown(decision),
                },
                by: by.clone(),
                reason: reason.clone(),
            }),
            _ => None,
        };
        explanation.awaited = awaited(&folded);
        (explanation.offers, explanation.proposal) = (offers, proposal);
        Ok(explanation)
    }

    /// Writes what a person decided. `revision` is the one they looked at, see
    /// [`explain`](Self::explain).
    ///
    /// A decision that could leave an effect behind or repeat one is only
    /// proposed: it is applied when another person sends [`Action::Approve`]
    /// for the revision with the proposal. If anything else is written in
    /// between, the proposal is void. An automated tool can only propose.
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
        let reason = cut(reason.trim().to_owned());
        let (step, undo, decision, by, approved_by) = match action {
            Action::Settle { .. } if reason.is_empty() => {
                let why = "a decision needs a reason".to_owned();
                return Err(ActError::NotApplicable(why));
            }
            Action::Settle { step, decision } => {
                let folded = read(&self.store, None, &mut loaded).await?;
                let said = self.said(&decision)?;
                let again = said == Said::RunAgain;
                let settled = folded.state.settle(&folded.plan, &step, said);
                let (undo, decision) =
                    settled.map_err(|why| ActError::NotApplicable(why.to_owned()))?;
                let by = self.caller.actor();
                if by.agent || !(again && may_run_again(&folded, &step, undo)) {
                    let record = Record::Proposed {
                        step,
                        undo,
                        decision,
                        by,
                        reason,
                    };
                    // Nothing changes for the execution.
                    let head = loaded.head.clone();
                    let revision = self.decide(loaded, record, head, Call::Nobody).await?;
                    return Ok(Acted::Proposed { revision });
                }
                (step, undo, decision, by, None)
            }
            Action::Approve => {
                // Nobody approves a value that nobody can show them.
                codec::open(&self.store, &mut loaded, None).await?;
                match loaded.records.last() {
                    Some(Record::Proposed {
                        step,
                        undo,
                        decision,
                        by,
                        ..
                    }) => {
                        if !self.caller.may_approve(by) {
                            return Err(ActError::Forbidden);
                        }
                        let approver = Some(self.caller.actor());
                        (step.clone(), *undo, decision.clone(), by.clone(), approver)
                    }
                    _ => {
                        let why = "nothing waits for approval".to_owned();
                        return Err(ActError::NotApplicable(why));
                    }
                }
            }
        };
        let record = Record::Settled {
            step,
            undo,
            decision,
            by,
            reason,
            approved_by,
        };
        let head = Head {
            wake_at: Some(Time::AT_ONCE),
            stands: false,
            ..loaded.head.clone()
        };
        let revision = self.decide(loaded, record, head, Call::Runners).await?;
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
                Said::Happened(value.map_err(|why| ActError::NotApplicable(why.to_owned()))?)
            }
            Decision::DidNotHappen => Said::DidNotHappen,
            Decision::RunAgain => Said::RunAgain,
        })
    }

    async fn decide(
        &self,
        loaded: Loaded,
        record: Record,
        head: Head,
        calls: Call,
    ) -> Result<u64, ActError> {
        let change = Change {
            head,
            ..Change::of(loaded, vec![record], calls)
        };
        match self.store.append(None, &change).await? {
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
