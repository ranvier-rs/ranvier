//! What there is to do now. The order of the questions is the order of the
//! table in `docs/spec/machine.md`.

use super::plan::{Kind, Node, Plan};
use super::record::{End, Time};
use super::state::{At, Done, Held, Lane, Path, State, UndoState};

/// One thing to do or to wait for. An execution with lanes has many at once.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Answer {
    /// Begin an attempt, but not before this time.
    Run {
        at: At,
        not_before: Option<Time>,
    },
    /// Begin to undo a step.
    Undo {
        at: At,
        not_before: Option<Time>,
    },
    /// Ask the conditions of a choice.
    Choose {
        at: At,
    },
    /// Stop waiting for a signal or a time.
    Drop {
        at: At,
    },
    /// Tell the child that it is to cancel.
    StopChild {
        at: At,
    },
    /// A signal, a time or a child is still to come.
    Wait {
        at: At,
        until: Option<Time>,
    },
    /// An attempt has no answer yet.
    Busy {
        at: At,
    },
    UndoBusy {
        at: At,
    },
    /// A person has to decide.
    Held {
        at: At,
        why: Held,
    },
    UndoHeld {
        at: At,
    },
    /// The value before `each` is not a list, or it is too long. Nothing about
    /// it is in the journal: another definition may make it fit.
    NoLanes {
        at: At,
    },
    Paused,
    End(End),
    Ended,
}

impl Answer {
    /// What a request to pause holds back.
    fn begins(&self) -> bool {
        matches!(
            self,
            Self::Run { .. } | Self::Undo { .. } | Self::Choose { .. }
        )
    }
}

/// Everything there is to do. It is never empty.
pub(crate) fn next(plan: &Plan, state: &State) -> Vec<Answer> {
    let root = &state.root;
    if state.ended.is_some() {
        return vec![Answer::Ended];
    }
    if root.is_through(plan) {
        return vec![Answer::End(End::Completed {
            value: root.output().clone(),
        })];
    }
    let (mut answers, back) = root.forward(plan, state.cancel.is_some(), &Path::new());
    if (state.cancel.is_some() || root.failed.is_some()) && answers.is_empty() {
        answers = root.undoing(plan, &Path::new(), true);
        if answers.is_empty() {
            let end = match (&root.failed, &state.cancel) {
                (Some(failed), _) => End::Failed(failed.clone()),
                (None, Some(by)) => End::Cancelled { by: by.clone() },
                (None, None) => unreachable!("it was asked above"),
            };
            return vec![Answer::End(end)];
        }
    } else {
        answers.extend(back);
    }
    if state.paused {
        for answer in answers.iter_mut().filter(|answer| answer.begins()) {
            *answer = Answer::Paused;
        }
    }
    answers
}

impl Lane {
    /// Whether the lane is to stop. It is not while nobody knows whether its
    /// step happened: to undo what is before it would leave that effect behind.
    pub(crate) fn stops(&self, halt: bool) -> bool {
        halt && !self.now.unsure && !self.now.insist
    }

    /// What there is to do to go on, and what there is to undo in optional
    /// lanes further in. `halt` is whether something around the lane is to stop.
    pub(crate) fn forward(
        &self,
        plan: &Plan,
        halt: bool,
        path: &Path,
    ) -> (Vec<Answer>, Vec<Answer>) {
        let halt = halt || self.failed.is_some();
        let at = || At {
            path: path.clone(),
            node: self.at,
        };
        let one = |answer| (vec![answer], Vec::new());
        let nothing = (Vec::new(), Vec::new());
        let Some(node) = plan.nodes.get(self.at) else {
            return nothing;
        };
        if let Some(sub) = &self.sub {
            let (mut ahead, mut back) = nothing;
            for (index, (plan, lane, optional)) in sub.parts(node).enumerate() {
                let mut path = path.clone();
                path.push((self.at, index));
                let (inner_ahead, inner_back) = lane.forward(plan, halt, &path);
                if optional && lane.failed.is_some() && inner_ahead.is_empty() {
                    back.extend(lane.undoing(plan, &path, false));
                } else {
                    back.extend(inner_back);
                }
                ahead.extend(inner_ahead);
            }
            return (ahead, back);
        }
        match node {
            Node::Step(_) => {}
            _ if halt => return nothing,
            Node::Choose(_) => return one(Answer::Choose { at: at() }),
            Node::All(_) | Node::Each(_) => return one(Answer::NoLanes { at: at() }),
        }
        let now = &self.now;
        if now.open {
            return one(match now.kind {
                Some(Kind::Signal | Kind::Sleep) if halt => Answer::Drop { at: at() },
                Some(Kind::Child) if halt && !now.told => Answer::StopChild { at: at() },
                Some(kind) if kind.waits() => Answer::Wait {
                    at: at(),
                    until: now.until,
                },
                _ => Answer::Busy { at: at() },
            });
        }
        if self.stops(halt) {
            return nothing;
        }
        one(match now.held {
            Some(why) => Answer::Held { at: at(), why },
            None => Answer::Run {
                at: at(),
                not_before: now.not_before,
            },
        })
    }

    /// What there is to do to undo this lane. To be asked only when nothing in
    /// it goes on.
    fn undoing(&self, plan: &Plan, path: &Path, is_root: bool) -> Vec<Answer> {
        let mut partial = Vec::new();
        self.partial(path, &mut partial);
        // A half that is left behind is an end; to undo what is before it, or
        // to go on beside it, is not.
        if !partial.is_empty() && (!is_root || self.has_undo_left(plan)) {
            let held = |at| Answer::Held {
                at,
                why: Held::Partial,
            };
            return partial.into_iter().map(held).collect();
        }
        let latest = self.latest_undo(plan, path);
        if !latest.is_empty() {
            return latest;
        }
        let mut held = Vec::new();
        self.each_undo(plan, path, &mut |at, state| {
            if state.is_held() {
                held.push(Answer::UndoHeld { at });
            }
        });
        held
    }

    /// The steps in this lane that are done in part.
    fn partial(&self, path: &Path, found: &mut Vec<At>) {
        if self.now.moved {
            found.push(At {
                path: path.clone(),
                node: self.at,
            });
        }
        for (node, sub) in self.subs() {
            for (index, lane) in sub.lanes.iter().enumerate() {
                let mut path = path.clone();
                path.push((node, index));
                lane.partial(&path, found);
            }
        }
    }

    /// Every step in this lane that is done and has an undo.
    pub(crate) fn each_undo(&self, plan: &Plan, path: &Path, found: &mut dyn FnMut(At, UndoState)) {
        for (node, done) in self.done.iter().enumerate() {
            if let (Done::Step { undo, .. }, Node::Step(step)) = (done, &plan.nodes[node])
                && step.undo.is_some()
            {
                found(
                    At {
                        path: path.clone(),
                        node,
                    },
                    undo.state,
                );
            }
        }
        for (node, sub) in self.subs() {
            for (index, (plan, lane, _)) in sub.parts(&plan.nodes[node]).enumerate() {
                let mut path = path.clone();
                path.push((node, index));
                lane.each_undo(plan, &path, found);
            }
        }
    }

    fn has_undo_left(&self, plan: &Plan) -> bool {
        let mut left = false;
        self.each_undo(plan, &Path::new(), &mut |_, state| {
            left |= state == UndoState::Due || state.is_held();
        });
        left
    }

    /// The undo of the node that was done last. What ran together is undone
    /// together.
    fn latest_undo(&self, plan: &Plan, path: &Path) -> Vec<Answer> {
        for node in (0..=self.done.len()).rev() {
            let mut found = Vec::new();
            if let (Some(Done::Step { undo, .. }), Some(Node::Step(step))) =
                (self.done.get(node), plan.nodes.get(node))
            {
                if step.undo.is_some() && undo.state == UndoState::Due {
                    let at = At {
                        path: path.clone(),
                        node,
                    };
                    found.push(if undo.open {
                        Answer::UndoBusy { at }
                    } else {
                        Answer::Undo {
                            at,
                            not_before: undo.not_before,
                        }
                    });
                }
            } else if let Some(sub) = self.sub_at(node) {
                for (index, (plan, lane, _)) in sub.parts(&plan.nodes[node]).enumerate() {
                    let mut path = path.clone();
                    path.push((node, index));
                    found.extend(lane.latest_undo(plan, &path));
                }
            }
            if !found.is_empty() {
                return found;
            }
        }
        Vec::new()
    }

    /// Nothing is left to do in this lane, so that what waits for it goes on:
    /// it is through, or it is optional and has undone everything.
    pub(crate) fn is_settled(&self, plan: &Plan, optional: bool) -> bool {
        if self.is_through(plan) {
            return true;
        }
        let mut partial = Vec::new();
        optional
            && self.failed.is_some()
            && self.forward(plan, true, &Path::new()).0.is_empty()
            && !self.has_undo_left(plan)
            && {
                self.partial(&Path::new(), &mut partial);
                partial.is_empty()
            }
    }
}
