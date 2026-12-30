//! What an event means. Every function gives the records to write; nothing has
//! happened until they are in the journal.

use super::next::{Answer, next};
use super::plan::{Kind, Plan, Step, UndoKind, hex};
use super::record::{Cause, Decision, Record, Request, Then, Time};
use super::state::{At, Done, Held, Lane, State, Undo, UndoState};
use crate::caller::Actor;
use crate::json::Json;
use sha2::{Digest, Sha256};
use std::time::Duration;

/// After this many runners were lost without progress, the step is likely what
/// kills them.
const MAX_LOST: u32 = 3;

/// How an attempt ended.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Answered {
    Ok(Json),
    /// It surely did not happen.
    Refused(String),
    /// The same, and it may work later.
    Temporary(String),
    /// The same, but not before this time has passed.
    Later(String, Duration),
    /// Nobody knows. An execution that was closed by a person is an answer of
    /// this kind to its parent.
    Unknown(String),
    /// The step gave no answer: a panic, the time limit, a value that cannot
    /// be written.
    Accident(Cause, String),
    /// The step stopped without an effect. Whether anybody wants that follows
    /// from the state.
    Interrupted,
    /// The step stopped without an effect after it was asked to, or the process
    /// ends before the step began.
    Stopped,
}

impl Answered {
    pub(crate) fn word(&self) -> &'static str {
        match self {
            Self::Ok(_) => "completed",
            Self::Refused(_) => "refused",
            Self::Temporary(_) | Self::Later(..) => "temporary",
            Self::Unknown(_) | Self::Accident(..) => "unknown",
            Self::Interrupted | Self::Stopped => "stopped",
        }
    }
}

/// What a person says about a step that waits for them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Said {
    Happened(Json),
    DidNotHappen,
    RunAgain,
}

impl Time {
    pub(crate) fn after(self, delay: Duration) -> Self {
        let delay = i64::try_from(delay.as_millis()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(delay))
    }
}

/// The key a step hands to whoever takes its effect: the same for every
/// attempt, another one for the undo and for every other step and execution.
/// After `versions` another step may have the address.
fn idempotency_key(execution: &str, address: &str, undo: bool, versions: usize) -> String {
    let undo = if undo { "undo" } else { "" };
    let mut text = format!("{execution}\n{address}\n{undo}");
    if versions > 0 {
        text.push_str(&format!("\n{versions}"));
    }
    hex(&Sha256::digest(text)[..16])
}

impl State {
    /// Whether the lane is to stop, for its own sake or for a lane around it.
    pub(crate) fn halts(&self, plan: &Plan, path: &[(usize, usize)]) -> bool {
        self.cancel.is_some()
            || (0..=path.len()).any(|length| self.lane(plan, &path[..length]).1.failed.is_some())
    }

    /// The step at a place, and the lane it is in.
    fn step<'a>(&'a self, plan: &'a Plan, at: &At) -> (&'a Step, &'a Lane) {
        let (plan, lane) = self.lane(plan, &at.path);
        let super::plan::Node::Step(step) = &plan.nodes[at.node] else {
            unreachable!("only steps are begun, answered and lost")
        };
        (step, lane)
    }

    fn undo<'a>(&'a self, plan: &'a Plan, at: &At) -> (&'a Step, &'a Undo) {
        let (step, lane) = self.step(plan, at);
        let Some(Done::Step { undo, .. }) = lane.done.get(at.node) else {
            unreachable!("only what is done is undone")
        };
        (step, undo)
    }

    /// `id` and `execution_key` are those of the execution.
    pub(crate) fn begin(
        &self,
        plan: &Plan,
        at: &At,
        (id, execution_key): (&str, &str),
        time: Time,
    ) -> Record {
        let (step, lane) = self.step(plan, at);
        let address = self.address(plan, at);
        let key = lane.now.key.clone();
        let of = |undo| idempotency_key(execution_key, &address, undo, self.versions);
        let how = step.kind(lane.now.instead);
        let has_limit = matches!(how, Kind::Signal | Kind::Sleep);
        Record::Began {
            attempt: lane.now.attempt + 1,
            how,
            key: key.unwrap_or_else(|| of(false)),
            step: address,
            until: has_limit.then(|| time.after(step.policy.timeout)),
            child: (how == Kind::Child).then(|| self.child_id(id, execution_key)),
        }
    }

    /// The record of a choice; `arm` is its number in this definition.
    pub(crate) fn choose(&self, plan: &Plan, at: &At, arm: usize) -> Record {
        let super::plan::Node::Choose(choose) = &self.lane(plan, &at.path).0.nodes[at.node] else {
            unreachable!("only a choice is made")
        };
        Record::Chose {
            step: self.address(plan, at),
            arm: choose.arms[arm].name.clone(),
        }
    }

    pub(crate) fn begin_undo(&self, plan: &Plan, at: &At, execution_key: &str) -> Record {
        let (step, undo) = self.undo(plan, at);
        let address = self.address(plan, at);
        let key = undo.key.clone();
        Record::UndoBegan {
            attempt: undo.attempt + 1,
            how: step.undo.unwrap_or(UndoKind::Once),
            key: key
                .unwrap_or_else(|| idempotency_key(execution_key, &address, true, self.versions)),
            step: address,
        }
    }

    /// The records for the answer of an attempt.
    pub(crate) fn answer(
        &self,
        plan: &Plan,
        at: &At,
        answered: Answered,
        time: Time,
    ) -> Vec<Record> {
        let (definition, lane) = self.step(plan, at);
        let now = &lane.now;
        let kind = now.kind.unwrap_or_default();
        let retry = definition.policy(now.instead).retry;
        let step = self.address(plan, at);
        let again = retry.after(now.used + 1).map(|delay| Then::Again {
            at: time.after(delay),
        });
        let interrupted = |step, cancel: bool| {
            let cancel = (cancel && self.cancel.is_none()).then(|| Record::Requested {
                what: Request::Cancel,
                by: Actor::library("stream"),
            });
            [Record::Interrupted { step }]
                .into_iter()
                .chain(cancel)
                .collect()
        };
        let unknown = |step, reason, again: Option<Then>| {
            vec![Record::Unknown {
                step,
                reason,
                then: again.unwrap_or(Then::Hold),
            }]
        };
        match answered {
            Answered::Ok(value) => vec![Record::Succeeded { step, value }],
            Answered::Refused(reason) => {
                let then = self.after_refusal(plan, at, Cause::Refused, false);
                vec![Record::Refused { step, reason, then }]
            }
            Answered::Later(reason, after) if again.is_some() => {
                let at = time.after(after);
                let then = Then::Again { at };
                vec![Record::Refused { step, reason, then }]
            }
            Answered::Temporary(reason) | Answered::Later(reason, _) => {
                let then =
                    again.unwrap_or_else(|| self.after_refusal(plan, at, Cause::Refused, false));
                vec![Record::Refused { step, reason, then }]
            }
            Answered::Unknown(reason) | Answered::Accident(_, reason) if kind != Kind::Stream => {
                let once = matches!(kind, Kind::Once | Kind::Child);
                unknown(step, reason, again.filter(|_| !once))
            }
            // Its effect is to hand out items, and its consumer sees the end.
            Answered::Unknown(reason) => {
                self.answer(plan, at, Answered::Accident(Cause::Fault, reason), time)
            }
            Answered::Accident(cause, reason) => {
                let then = self.after_refusal(plan, at, cause, false);
                vec![Record::Refused { step, reason, then }]
            }
            // What a stream has handed out cannot be handed out again.
            Answered::Stopped => interrupted(step, kind == Kind::Stream),
            Answered::Interrupted if kind == Kind::Stream => interrupted(step, true),
            Answered::Interrupted if self.paused || lane.stops(self.halts(plan, &at.path)) => {
                interrupted(step, false)
            }
            // Nobody asked. Without this, a step that turns its own time limit
            // into an interruption would be repeated for ever.
            Answered::Interrupted => {
                let reason = "stopped without being asked to".to_owned();
                if now.unsure {
                    unknown(step, reason, again)
                } else {
                    self.answer(plan, at, Answered::Temporary(reason), time)
                }
            }
        }
    }

    /// `decided` is whether a person says so: then nobody is asked again.
    fn after_refusal(&self, plan: &Plan, at: &At, cause: Cause, decided: bool) -> Then {
        let (step, lane) = self.step(plan, at);
        if lane.now.moved {
            Then::Hold
        } else if step.instead.is_some() && !lane.now.instead {
            Then::Instead
        } else if step.hold_on_refusal && !decided {
            Then::Hold
        } else {
            Then::Undo {
                lane: self.scope(plan, &at.path),
                cause,
            }
        }
    }

    pub(crate) fn answer_undo(
        &self,
        plan: &Plan,
        at: &At,
        answered: Answered,
        time: Time,
    ) -> Record {
        let (definition, undo) = self.undo(plan, at);
        let step = self.address(plan, at);
        let again = definition.policy.retry.after(undo.used + 1);
        let again = again.map_or(Then::Hold, |delay| Then::Again {
            at: time.after(delay),
        });
        let repeats = undo.kind.is_some_and(UndoKind::may_repeat);
        match answered {
            Answered::Ok(_) => Record::UndoSucceeded { step },
            Answered::Refused(reason) => Record::UndoRefused {
                step,
                reason,
                then: Then::Hold,
            },
            Answered::Temporary(reason) => Record::UndoRefused {
                step,
                reason,
                then: again,
            },
            Answered::Later(reason, after) => Record::UndoRefused {
                step,
                reason,
                then: match again {
                    Then::Again { .. } => Then::Again {
                        at: time.after(after),
                    },
                    last => last,
                },
            },
            Answered::Unknown(reason) | Answered::Accident(_, reason) => {
                let then = if repeats { again } else { Then::Hold };
                Record::UndoUnknown { step, reason, then }
            }
            Answered::Stopped => Record::UndoInterrupted { step },
            Answered::Interrupted if self.paused => Record::UndoInterrupted { step },
            Answered::Interrupted => {
                let reason = "stopped without being asked to".to_owned();
                Record::UndoRefused {
                    step,
                    reason,
                    then: again,
                }
            }
        }
    }

    /// The runner of an attempt is gone. Not to be asked for steps that wait:
    /// they lose nothing.
    pub(crate) fn lose(&self, plan: &Plan, at: &At, runner: &str, time: Time) -> Vec<Record> {
        let (_, lane) = self.step(plan, at);
        let then = match lane.now.kind.unwrap_or_default() {
            Kind::Once => Then::Hold,
            _ if lane.now.lost + 1 >= MAX_LOST => Then::Hold,
            _ => Then::Again { at: time },
        };
        let step = self.address(plan, at);
        let mut records = vec![Record::Lost {
            step,
            runner: runner.to_owned(),
            then,
        }];
        if self.needs_consumer(plan) {
            records.push(Record::Requested {
                what: Request::Cancel,
                by: Actor::library("stream"),
            });
        }
        records
    }

    pub(crate) fn lose_undo(&self, plan: &Plan, at: &At, runner: &str, time: Time) -> Record {
        let (_, undo) = self.undo(plan, at);
        let repeats = undo.kind.is_some_and(UndoKind::may_repeat);
        let then = if repeats && undo.lost + 1 < MAX_LOST {
            Then::Again { at: time }
        } else {
            Then::Hold
        };
        Record::UndoLost {
            step: self.address(plan, at),
            runner: runner.to_owned(),
            then,
        }
    }

    /// An answer from a runner that was taken for dead. It is as good as any
    /// if nobody has decided without it; otherwise it is only noted. So is one
    /// that came from another version of the definition: there is no plan then.
    pub(crate) fn late(
        &self,
        plan: Option<&Plan>,
        step: &str,
        undo: bool,
        attempt: u32,
        answered: Answered,
        time: Time,
    ) -> Vec<Record> {
        let answer = match answered {
            Answered::Ok(_) => "succeeded",
            Answered::Refused(_) | Answered::Temporary(_) | Answered::Later(..) => "refused",
            Answered::Unknown(_) | Answered::Accident(..) => "unknown",
            Answered::Interrupted | Answered::Stopped => "interrupted",
        };
        if self.ended.is_none()
            && answer != "interrupted"
            && let Some(plan) = plan
            && let Some(at) = self.at(plan, step)
        {
            let lane = self.lane(plan, &at.path).1;
            if undo {
                if let Some(Done::Step { undo, .. }) = lane.done.get(at.node)
                    && undo.state == UndoState::Lost
                    && undo.attempt == attempt
                {
                    return vec![self.answer_undo(plan, &at, answered, time)];
                }
            } else if at.node == lane.at
                && lane.now.held == Some(Held::Lost)
                && lane.now.attempt == attempt
            {
                return self.answer(plan, &at, answered, time);
            }
        }
        vec![Record::Late {
            step: step.to_owned(),
            undo,
            attempt,
            answer: answer.to_owned(),
        }]
    }

    /// What a person may say about the step with this address, and what follows
    /// from it: whether it is an undo, and the decision to write.
    pub(crate) fn settle(
        &self,
        plan: &Plan,
        step: &str,
        said: Said,
    ) -> Result<(bool, Decision), &'static str> {
        let held = next(plan, self)
            .into_iter()
            .find_map(|answer| match answer {
                Answer::Held { at, .. } if self.address(plan, &at) == step => Some((false, at)),
                Answer::UndoHeld { at } if self.address(plan, &at) == step => Some((true, at)),
                _ => None,
            });
        let (undo, at) = held.ok_or("the step does not wait for a decision")?;
        if undo {
            return Ok((
                true,
                match said {
                    Said::Happened(_) => Decision::Happened { value: None },
                    Said::DidNotHappen => Decision::DidNotHappen { then: None },
                    Said::RunAgain => Decision::RunAgain { finish: false },
                },
            ));
        }
        let now = &self.step(plan, &at).1.now;
        let decision = match said {
            Said::RunAgain => Decision::RunAgain {
                finish: now.moved && self.halts(plan, &at.path),
            },
            _ if now.moved => return Err("the step is done in part: it can only go on"),
            Said::Happened(_) if !now.unsure => return Err("the step surely did not happen"),
            Said::Happened(value) => Decision::Happened { value: Some(value) },
            Said::DidNotHappen => {
                let then = self.after_refusal(plan, &at, Cause::Refused, true);
                Decision::DidNotHappen { then: Some(then) }
            }
        };
        Ok((false, decision))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stp_010_idempotency_keys() {
        let keys = [
            idempotency_key("k1", "charge", false, 0),
            idempotency_key("k1", "charge", true, 0),
            idempotency_key("k1", "pack/1/charge", false, 0),
            idempotency_key("k2", "charge", false, 0),
            idempotency_key("k1", "charge", false, 1),
            idempotency_key("k1", "charge", true, 1),
        ];
        let different: std::collections::BTreeSet<_> = keys.iter().collect();
        assert_eq!(different.len(), keys.len());
        // Whoever takes the effects remembers this value: it must never change.
        assert_eq!(keys[0], "91a36c7ddbc74f838243d00e25fa7345");
    }

    /// Dashboards and alerts are made with these.
    #[test]
    fn obs_005_the_words_of_an_outcome() {
        let (why, soon) = (String::new(), Duration::ZERO);
        for (answered, word) in [
            (Answered::Ok(Json::null()), "completed"),
            (Answered::Refused(why.clone()), "refused"),
            (Answered::Temporary(why.clone()), "temporary"),
            (Answered::Later(why.clone(), soon), "temporary"),
            (Answered::Unknown(why.clone()), "unknown"),
            (Answered::Accident(Cause::Fault, why), "unknown"),
            (Answered::Interrupted, "stopped"),
            (Answered::Stopped, "stopped"),
        ] {
            assert_eq!(answered.word(), word);
        }
    }
}
