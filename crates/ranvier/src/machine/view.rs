//! Where an execution stands, for the row of the store and for people.

use super::next::{Answer, next};
use super::plan::Plan;
use super::record::{End, Time};
use super::state::{At, Done, Held, State};
use serde::{Deserialize, Serialize};
use std::fmt;

/// How an execution stands. This is the `state` of its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Phase {
    /// There is something to do, and nobody does it yet.
    Ready,
    /// A runner works on it.
    Running,
    /// It waits for the next attempt, a time, a signal or another execution.
    Waiting,
    /// Somebody has paused it.
    Paused,
    /// A person has to decide.
    Held,
    /// Every step succeeded.
    Completed,
    /// A step was refused, and everything before it is undone.
    Failed,
    /// It was cancelled, and everything is undone.
    Cancelled,
    /// A person ended it as it was.
    Closed,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.word())
    }
}

impl Phase {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Paused => "paused",
            Self::Held => "held",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Closed => "closed",
        }
    }

    pub(crate) fn has_ended(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Closed
        )
    }
}

/// A step that waits for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Waits {
    pub(crate) step: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct View {
    pub(crate) phase: Phase,
    /// The step it is about, and why it does not go on.
    pub(crate) step: Option<String>,
    pub(crate) reason: Option<String>,
    /// When there is something to do next: at once, or at a time.
    pub(crate) due: Option<Due>,
    /// It does not go on by itself.
    pub(crate) stands: bool,
    pub(crate) waits: Vec<Waits>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Due {
    Now,
    At(Time),
}

/// Whether a person may end the execution as it is; the store asks its row.
#[cfg(test)]
pub(super) fn may_close(view: &View) -> bool {
    view.phase == Phase::Held && view.stands
}

/// What is written then.
#[cfg(test)]
pub(super) fn closed(by: crate::caller::Actor) -> End {
    End::Closed {
        by,
        reason: "gone".to_owned(),
        approved_by: None,
    }
}

impl State {
    pub(crate) fn view(&self, plan: &Plan) -> View {
        self.view_of(plan, next(plan, self))
    }

    /// The same if this is all there is to do.
    pub(crate) fn view_of(&self, plan: &Plan, answers: Vec<Answer>) -> View {
        let mut view = View {
            phase: Phase::Paused,
            step: None,
            reason: None,
            due: None,
            stands: true,
            waits: Vec::new(),
        };
        if let Some(end) = &self.ended {
            (view.phase, view.step, view.reason) = match end {
                End::Completed { .. } => (Phase::Completed, None, None),
                End::Failed(failed) => (
                    Phase::Failed,
                    Some(failed.step.clone()),
                    Some(failed.reason.clone()),
                ),
                End::Cancelled { .. } => (Phase::Cancelled, None, None),
                End::Closed { reason, .. } => (Phase::Closed, None, Some(reason.clone())),
            };
            return view;
        }
        let (mut first, mut runs, mut waits) = (None, false, false);
        for answer in answers {
            let due = match &answer {
                Answer::Run { not_before, .. } | Answer::Undo { not_before, .. } => {
                    Some(not_before.map_or(Due::Now, Due::At))
                }
                Answer::Wait { until, .. } => {
                    waits = true;
                    until.map(Due::At)
                }
                Answer::Choose { .. }
                | Answer::Drop { .. }
                | Answer::StopChild { .. }
                | Answer::End(_) => Some(Due::Now),
                Answer::Busy { .. } | Answer::UndoBusy { .. } => {
                    runs = true;
                    None
                }
                Answer::Held { at, .. } | Answer::UndoHeld { at } | Answer::NoLanes { at } => {
                    let step = self.address(plan, at);
                    view.waits.push(Waits {
                        step,
                        reason: self.reason(plan, at, &answer),
                    });
                    None
                }
                Answer::Paused | Answer::Ended => None,
            };
            view.due = [view.due, due].into_iter().flatten().min();
            if let Answer::Run { at, .. }
            | Answer::Undo { at, .. }
            | Answer::Choose { at }
            | Answer::Busy { at }
            | Answer::UndoBusy { at }
            | Answer::Wait { at, .. } = &answer
            {
                first.get_or_insert_with(|| at.clone());
            }
        }
        view.stands = view.due.is_none() && !runs && !waits;
        if let Some(held) = view.waits.first() {
            view.phase = Phase::Held;
            view.step = Some(held.step.clone());
            view.reason = Some(held.reason.clone());
            return view;
        }
        if let Some(at) = &first {
            view.step = Some(self.address(plan, at));
        }
        view.phase = match view.due {
            _ if runs => Phase::Running,
            Some(Due::Now) => Phase::Ready,
            _ if view.stands => Phase::Paused,
            _ => Phase::Waiting,
        };
        view
    }

    /// Why a step waits for a person.
    fn reason(&self, plan: &Plan, at: &At, answer: &Answer) -> String {
        let lane = self.lane(plan, &at.path).1;
        let reason = match lane.done.get(at.node) {
            Some(Done::Step { undo, .. }) => undo.reason.as_deref(),
            _ => lane.now.reason.as_deref(),
        };
        match answer {
            Answer::Held {
                why: Held::LostRepeatedly,
                ..
            } => "it was lost three times".into(),
            Answer::Held {
                why: Held::Partial, ..
            } if reason.is_none() => "it is done in part".into(),
            Answer::NoLanes { .. } => "the value is not a list of at most 1,000 items".into(),
            _ => reason.unwrap_or("nobody knows").to_owned(),
        }
    }
}
