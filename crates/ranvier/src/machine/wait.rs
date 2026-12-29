//! Steps that wait: for a signal, for a time, or for another execution.

use super::decide::Answered;
use super::next::{Answer, next};
use super::plan::{Kind, Node, Plan};
use super::record::{End, Time};
use super::state::{At, Lane, MAX_LANES, State};
use crate::json::Json;

/// The step a signal is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) address: String,
    /// The definition says that not everybody may answer.
    pub(crate) guarded: bool,
    /// The step is passed, or will never be.
    pub(crate) is_over: bool,
}

/// Why there is no such step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Nowhere {
    Unknown,
    /// More than one waits for this signal.
    Ambiguous,
}

/// A step that waits for the signal, by the names on the way to it.
struct Found {
    names: Vec<String>,
    guarded: bool,
    is_over: bool,
    /// It is in a lane that was not chosen.
    is_aside: bool,
}

/// Stands for the lanes of a list that is not there yet.
const ANY: &str = "*";

impl Found {
    /// Whether the step is in this lane. If the lane is one of a list that is
    /// not there yet, it is that one from now on.
    fn is_within(&mut self, lane: &[&str]) -> bool {
        let is_lane = |(name, wanted): (&String, &&str)| {
            let index = wanted.parse::<usize>();
            let is_index =
                index.is_ok_and(|index| index < MAX_LANES && index.to_string() == *wanted);
            name == wanted || name == ANY && is_index
        };
        let is_within = lane.len() < self.names.len() && self.names.iter().zip(lane).all(is_lane);
        if is_within {
            for (name, wanted) in self.names.iter_mut().zip(lane) {
                (*wanted).clone_into(name);
            }
        }
        is_within
    }
}

impl State {
    /// The step that waits, has waited or will wait for the signal of this
    /// name: the only one in the execution, or in the lane with the address
    /// `within`.
    pub(crate) fn place_of(
        &self,
        plan: &Plan,
        signal: &str,
        within: Option<&str>,
    ) -> Result<Place, Nowhere> {
        let mut found = Vec::new();
        let is_over = self.ended.is_some() || self.cancel.is_some();
        search(
            plan,
            Some(&self.root),
            signal,
            (is_over, false),
            &mut Vec::new(),
            &mut found,
        );
        if let Some(lane) = within {
            let lane: Vec<_> = lane.split('/').collect();
            found.retain_mut(|found| found.is_within(&lane));
        }
        // What was not chosen is in nobody's way.
        if found.iter().any(|found| !found.is_aside) {
            found.retain(|found| !found.is_aside);
        }
        match found.as_slice() {
            [] => Err(Nowhere::Unknown),
            [found] if !found.names.iter().any(|name| name == ANY) => Ok(Place {
                address: found.names.join("/"),
                guarded: found.guarded,
                is_over: found.is_over,
            }),
            _ => Err(Nowhere::Ambiguous),
        }
    }

    /// What a step gives that waited for a signal or a time, or nothing while it
    /// still does. A signal that is in the journal came before the end of the
    /// time, which is not there.
    pub(crate) fn arrived(&self, plan: &Plan, at: &At, now: Time) -> Option<Json> {
        let lane = self.lane(plan, &at.path).1;
        let is_over = lane.now.until.is_some_and(|until| until <= now);
        let before = lane.input_of(at.node).clone();
        match lane.now.kind? {
            Kind::Sleep => is_over.then_some(before),
            Kind::Signal => {
                let answer = self.signals.get(&self.address(plan, at)).cloned();
                let answer = answer.or_else(|| is_over.then(Json::null));
                answer.map(|answer| Json::list([before, answer]))
            }
            _ => None,
        }
    }

    /// The executions whose end is waited for.
    pub(crate) fn awaited(&self, plan: &Plan) -> Vec<String> {
        let of = |answer| match answer {
            Answer::Wait { at, .. } | Answer::StopChild { at } => {
                self.lane(plan, &at.path).1.now.child.clone()
            }
            _ => None,
        };
        next(plan, self).into_iter().filter_map(of).collect()
    }

    /// The id of the next execution that is started for a step of the one with
    /// this id. No application can give it: it begins with `~`. The key is
    /// random, so that an id that is used again after a purge does not meet the
    /// children of the first execution.
    pub(super) fn child_id(&self, id: &str, execution_key: &str) -> String {
        format!("{}-{}", belonging(id, execution_key), self.children + 1)
    }
}

/// `(is_over, is_aside)` is that of the lane.
fn search(
    plan: &Plan,
    lane: Option<&Lane>,
    signal: &str,
    (is_over, is_aside): (bool, bool),
    names: &mut Vec<String>,
    found: &mut Vec<Found>,
) {
    let is_over = is_over || lane.is_some_and(|lane| lane.failed.is_some());
    for (index, node) in plan.nodes.iter().enumerate() {
        let is_over = is_over || lane.is_some_and(|lane| index < lane.at);
        let sub = lane.and_then(|lane| lane.sub_at(index));
        names.push(node.name().to_owned());
        let mut inner = |name: &str, plan: &Plan, lane, is_aside| {
            names.push(name.to_owned());
            search(
                plan,
                lane,
                signal,
                (is_over || is_aside, is_aside),
                names,
                found,
            );
            names.pop();
        };
        match node {
            Node::Step(step) if step.kind == Kind::Signal && step.name == signal => {
                found.push(Found {
                    names: names.clone(),
                    guarded: step.guarded,
                    is_over,
                    is_aside,
                });
            }
            Node::Step(_) => {}
            Node::All(all) => {
                for (index, part) in all.lanes.iter().enumerate() {
                    let lane = sub.map(|sub| &sub.lanes[index]);
                    inner(&part.plan.name, &part.plan, lane, is_aside);
                }
            }
            Node::Each(each) => match sub {
                None => inner(ANY, &each.lane.plan, None, is_aside),
                Some(sub) => {
                    for (index, lane) in sub.lanes.iter().enumerate() {
                        inner(&index.to_string(), &each.lane.plan, Some(lane), is_aside);
                    }
                }
            },
            Node::Choose(choose) => {
                let chosen = sub.and_then(|sub| sub.arm);
                for (index, arm) in choose.arms.iter().enumerate() {
                    let is_chosen = chosen == Some(index);
                    let lane = sub.filter(|_| is_chosen).map(|sub| &sub.lanes[0]);
                    let is_aside = is_aside || chosen.is_some() && !is_chosen;
                    inner(&arm.name, arm, lane, is_aside);
                }
            }
        }
        names.pop();
    }
}

impl End {
    /// What the end of an execution means for the step that waited for it.
    pub(crate) fn answer(self) -> Answered {
        match self {
            Self::Completed { value } => Answered::Ok(value),
            // It has undone what it did.
            Self::Failed(failed) => {
                Answered::Refused(format!("{}: {}", failed.step, failed.reason))
            }
            Self::Cancelled { by } => {
                Answered::Refused(format!("it was cancelled by {}", by.subject))
            }
            Self::Closed { by, reason, .. } => {
                let by = by.subject;
                Answered::Unknown(format!("it was closed as it was by {by}: {reason}"))
            }
        }
    }
}
/// How the ids begin of the executions that Ranvier starts because of this one.
/// The part of the random key tells it from another execution that had the same
/// id before.
pub(crate) fn belonging(id: &str, execution_key: &str) -> String {
    let begins = if id.starts_with('~') { "" } else { "~" };
    let key = execution_key.get(..8).unwrap_or(execution_key);
    format!("{begins}{id}~{key}")
}
