//! Goes through every state an execution can reach, for many definitions, and
//! asks in each whether the promises hold. A state is a folded journal, so that
//! there is no limit to the length of a journal.
//!
//! The search began as a model in Python, before there was code. For the 2,004
//! definitions they had in common, both reached the same number of states in
//! each. This one has more definitions, and answers that come late to an undo.
//!
//! What is not here: time (whatever waits for a time may go on at once), values
//! that cannot be read, and writers that race. Those are the tests of the
//! runner and of the stores.

mod plans;
pub(crate) mod written;

use super::adopt::{Adoption, Written, adopt};
use super::decide::{Answered, Said};
use super::next::{Answer, next};
use super::plan::{Kind, Node, Plan, UndoKind};
use super::record::{Cause, Decision, End, Failed, Record, Request, Started, Time};
use super::state::{At, Done, Held, Lane, State, Undo, UndoState};
use super::view::{closed, may_close};
use crate::caller::{Actor, Caller};
use crate::json::Json;
use plans::With;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const NOW: Time = Time(0);

/// What happened between two states.
#[derive(Clone, Default)]
struct Move {
    label: &'static str,
    at: Option<At>,
    undo: bool,
    records: Vec<Record>,
    /// The address of a repeated transaction that committed a round.
    round: Option<String>,
}

/// A state, and whether the consumer of the stream is gone.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Stand {
    state: State,
    gone: bool,
}

impl Lane {
    /// Without what is only told and never decides.
    fn bare(&mut self) {
        self.input = list();
        self.now.bare();
        self.failed = self.failed.take().map(|_| nothing());
        for done in &mut self.done {
            match done {
                Done::Step {
                    output,
                    instead,
                    undo,
                } => {
                    *output = list();
                    // For the names in `adopt`; here they are all the same.
                    *instead = false;
                    *undo = Undo {
                        state: undo.state,
                        open: undo.open,
                        kind: undo.kind,
                        used: undo.used,
                        lost: undo.lost,
                        unsure: undo.unsure,
                        ..Undo::default()
                    };
                }
                Done::Lanes { output, sub } => {
                    *output = list();
                    sub.lanes.iter_mut().for_each(Self::bare);
                }
            }
        }
        if let Some(sub) = &mut self.sub {
            sub.lanes.iter_mut().for_each(Self::bare);
        }
    }
}

impl super::state::Now {
    fn bare(&mut self) {
        self.attempt = 0;
        self.key = None;
        self.not_before = None;
        self.until = None;
        self.child = None;
        self.reason = None;
        // Two names for a person to read; the same follows from both.
        if self.held == Some(Held::Accident) {
            self.held = Some(Held::Unknown);
        }
    }
}

fn nothing() -> Failed {
    Failed {
        step: String::new(),
        cause: Cause::Refused,
        reason: String::new(),
    }
}

fn somebody() -> Actor {
    Actor {
        subject: String::new(),
        via: None,
        agent: false,
    }
}

impl State {
    fn bare(mut self) -> Self {
        self.root.bare();
        // It names children and never decides.
        self.children = 0;
        self.cancel = self.cancel.map(|_| somebody());
        self.ended = self.ended.map(|end| match end {
            End::Completed { .. } => End::Completed {
                value: Json::null(),
            },
            End::Failed(_) => End::Failed(nothing()),
            End::Cancelled { .. } => End::Cancelled { by: somebody() },
            End::Closed { by, .. } => closed(by),
        });
        self
    }

    fn after(&self, plan: &Plan, step: &Move) -> Self {
        let mut state = self.clone();
        for record in &step.records {
            if let Err(unfit) = state.apply(plan, record) {
                panic!("{record:?} does not fit: {unfit:?}");
            }
        }
        if let Some(round) = &step.round {
            state.progress(plan, round).unwrap();
        }
        state.bare()
    }

    /// Every lane with its plan, its path, and whether it is optional.
    fn lanes<'a>(&'a self, plan: &'a Plan) -> Vec<LaneAt<'a>> {
        lanes(plan, &self.root, &[], false)
    }

    fn insists(&self, plan: &Plan) -> bool {
        self.lanes(plan)
            .iter()
            .any(|(_, lane, _, _)| lane.now.insist)
    }
}

type LaneAt<'a> = (&'a Plan, &'a Lane, Vec<(usize, usize)>, bool);

fn lanes<'a>(
    plan: &'a Plan,
    lane: &'a Lane,
    path: &[(usize, usize)],
    optional: bool,
) -> Vec<LaneAt<'a>> {
    let mut found = vec![(plan, lane, path.to_vec(), optional)];
    for (node, sub) in lane.subs() {
        for (index, (plan, lane, optional)) in sub.parts(&plan.nodes[node]).enumerate() {
            let path = [path, &[(node, index)]].concat();
            found.extend(lanes(plan, lane, &path, optional));
        }
    }
    found
}

// ── What can happen ─────────────────────────────────────────────────────

fn moves(plan: &Plan, stand: &Stand) -> Vec<Move> {
    let state = &stand.state;
    let needs_consumer = state.needs_consumer(plan);
    let answers = next(plan, state);
    let mut found = Vec::new();
    if answers == [Answer::Ended] {
        return found;
    }
    let mut add = |label, at: Option<&At>, undo, records| {
        found.push(Move {
            label,
            at: at.cloned(),
            undo,
            records,
            round: None,
        });
    };
    let request = |what| {
        vec![Record::Requested {
            what,
            by: somebody(),
        }]
    };
    if state.cancel.is_none() || state.insists(plan) {
        add("cancel", None, false, request(Request::Cancel));
    }
    if needs_consumer {
        if !stand.gone {
            add("consumer lost", None, false, request(Request::Cancel));
        }
    } else if state.paused {
        add("resume", None, false, request(Request::Resume));
    } else {
        add("pause", None, false, request(Request::Pause));
    }
    if may_close(&state.view(plan)) {
        add(
            "close",
            None,
            false,
            vec![Record::Ended(closed(somebody()))],
        );
    }
    for answer in &answers {
        match answer {
            Answer::End(end) => add("ended", None, false, vec![Record::Ended(end.clone())]),
            Answer::Paused | Answer::Ended => {}
            Answer::NoLanes { .. } => {
                panic!("the values of the test are lists where a list is due")
            }
            Answer::Choose { at } => {
                let (inner, _) = state.lane(plan, &at.path);
                let Node::Choose(choose) = &inner.nodes[at.node] else {
                    panic!("no choice")
                };
                for arm in &choose.arms {
                    let record = Record::Chose {
                        step: state.address(plan, at),
                        arm: arm.name.clone(),
                    };
                    add("chose", Some(at), false, vec![record]);
                }
            }
            Answer::Run { at, .. } => add(
                "began",
                Some(at),
                false,
                vec![state.begin(plan, at, ("", ""), NOW)],
            ),
            Answer::Undo { at, .. } => add(
                "undo began",
                Some(at),
                true,
                vec![state.begin_undo(plan, at, "")],
            ),
            Answer::Drop { at } => {
                add(
                    "dropped",
                    Some(at),
                    false,
                    vec![Record::Interrupted {
                        step: state.address(plan, at),
                    }],
                );
            }
            Answer::Wait { at, .. } | Answer::Busy { at } | Answer::StopChild { at } => {
                let records = |answered| state.answer(plan, at, answered, NOW);
                if matches!(answer, Answer::StopChild { .. }) {
                    add(
                        "told child",
                        Some(at),
                        false,
                        vec![Record::ToldChild {
                            step: state.address(plan, at),
                        }],
                    );
                }
                let kind = state.lane(plan, &at.path).1.now.kind.unwrap();
                match kind {
                    Kind::Signal | Kind::Sleep => {
                        add("answered", Some(at), false, records(value()))
                    }
                    Kind::Child => {
                        add("child completed", Some(at), false, records(value()));
                        add(
                            "child failed",
                            Some(at),
                            false,
                            records(Answered::Refused(text())),
                        );
                        add(
                            "child closed",
                            Some(at),
                            false,
                            records(Answered::Unknown(text())),
                        );
                    }
                    kind => {
                        for (label, answered) in outcomes() {
                            add(label, Some(at), false, records(answered));
                        }
                        add("lost", Some(at), false, state.lose(plan, at, "", NOW));
                        if kind == Kind::Rounds {
                            add("round", Some(at), false, Vec::new());
                        }
                        if matches!(kind, Kind::Tx | Kind::Rounds) {
                            let escaped = Record::Escaped {
                                step: state.address(plan, at),
                                undo: false,
                                reason: text(),
                            };
                            add("escaped", Some(at), false, vec![escaped]);
                        }
                    }
                }
            }
            Answer::Held { at, why } => {
                let step = state.address(plan, at);
                for (label, said) in decisions() {
                    if let Ok((undo, decision)) = state.settle(plan, &step, said) {
                        assert!(!undo);
                        add(label, Some(at), false, settled(&step, undo, decision));
                    }
                }
                if *why == Held::Lost {
                    let attempt = state.lane(plan, &at.path).1.now.attempt;
                    for (label, answered) in outcomes() {
                        add(
                            late(label),
                            Some(at),
                            false,
                            state.late(Some(plan), &step, false, attempt, answered, NOW),
                        );
                    }
                    let (inner, lane) = state.lane(plan, &at.path);
                    if lane.now.instead {
                        let lane = step.rfind('/').map_or("", |end| &step[..=end]);
                        let refused = format!("{lane}{}", inner.nodes[at.node].name());
                        let late = state.late(Some(plan), &refused, false, 0, value(), NOW);
                        assert!(matches!(late[..], [Record::Late { .. }]), "{late:?}");
                    }
                }
            }
            Answer::UndoBusy { at } => {
                for (label, answered) in outcomes() {
                    add(
                        undone(label),
                        Some(at),
                        true,
                        vec![state.answer_undo(plan, at, answered, NOW)],
                    );
                }
                add(
                    "undo lost",
                    Some(at),
                    true,
                    vec![state.lose_undo(plan, at, "", NOW)],
                );
                let lane = state.lane(plan, &at.path).1;
                if let Some(Done::Step { undo, .. }) = lane.done.get(at.node)
                    && undo.kind == Some(UndoKind::Tx)
                {
                    let escaped = Record::Escaped {
                        step: state.address(plan, at),
                        undo: true,
                        reason: text(),
                    };
                    add("undo escaped", Some(at), true, vec![escaped]);
                }
            }
            Answer::UndoHeld { at } => {
                let step = state.address(plan, at);
                for (label, said) in decisions() {
                    let (undo, decision) = state.settle(plan, &step, said).unwrap();
                    assert!(undo);
                    add(
                        settled_undo(label),
                        Some(at),
                        true,
                        settled(&step, undo, decision),
                    );
                }
            }
        }
    }
    for step in found.iter_mut().filter(|step| step.label == "round") {
        step.round = step.at.as_ref().map(|at| state.address(plan, at));
    }
    found
}

/// The value of everything: a list, so that `each` may stand anywhere.
fn list() -> Json {
    // One for each thread: they would all count the same reference.
    thread_local!(static LIST: Json = Json::of(&[0, 0]).unwrap());
    LIST.with(Json::clone)
}

fn text() -> String {
    String::new()
}

fn value() -> Answered {
    Answered::Ok(list())
}

fn outcomes() -> [(&'static str, Answered); 7] {
    [
        ("ok", value()),
        ("refused", Answered::Refused(text())),
        ("temporary", Answered::Temporary(text())),
        ("unknown", Answered::Unknown(text())),
        ("accident", Answered::Accident(Cause::Fault, text())),
        ("interrupted", Answered::Interrupted),
        ("shutdown", Answered::Stopped),
    ]
}

fn late(label: &str) -> &'static str {
    if label == "ok" {
        "late ok"
    } else {
        "late answer"
    }
}

fn undone(label: &str) -> &'static str {
    match label {
        "ok" => "undone",
        "refused" => "undo refused",
        "temporary" => "undo temporary",
        "unknown" | "accident" => "undo accident",
        "interrupted" => "undo interrupted",
        _ => "undo shutdown",
    }
}

fn decisions() -> [(&'static str, Said); 3] {
    [
        ("happened", Said::Happened(list())),
        ("did not happen", Said::DidNotHappen),
        ("run again", Said::RunAgain),
    ]
}

fn settled_undo(label: &str) -> &'static str {
    match label {
        "happened" => "undo happened",
        "did not happen" => "undo waived",
        _ => "undo again",
    }
}

fn settled(step: &str, undo: bool, decision: Decision) -> Vec<Record> {
    vec![Record::Settled {
        step: step.into(),
        undo,
        decision,
        by: somebody(),
        reason: text(),
        approved_by: None,
    }]
}

// ── The promises ────────────────────────────────────────────────────────

/// It goes on from a step only by these.
const FORWARD: [&str; 5] = ["ok", "happened", "late ok", "answered", "child completed"];
const ACCIDENTS: [&str; 5] = ["lost", "accident", "unknown", "child closed", "escaped"];

/// The parts of the execution around a lane that are to stop.
fn stopping<'a>(
    state: &State,
    path: &'a [(usize, usize)],
    plan: &Plan,
) -> Vec<&'a [(usize, usize)]> {
    let is_root = state.cancel.is_some() || state.root.failed.is_some();
    let inner = (1..=path.len()).filter(|&n| state.lane(plan, &path[..n]).1.failed.is_some());
    is_root
        .then_some(0)
        .into_iter()
        .chain(inner)
        .map(|n| &path[..n])
        .collect()
}

/// Nothing in the lane is under way, unknown, or done in part.
fn is_quiet(plan: &Plan, lane: &Lane) -> bool {
    lanes(plan, lane, &[], false).iter().all(|(_, lane, _, _)| {
        let now = &lane.now;
        !(now.open || now.unsure || now.moved || now.insist)
    })
}

/// It has begun to undo. What optional lanes further in undid does not count.
fn has_undone(plan: &Plan, lane: &Lane) -> bool {
    let touched = |done: &Done| match done {
        Done::Step { undo, .. } => *undo != Undo::default(),
        Done::Lanes { .. } => false,
    };
    lane.done.iter().any(touched)
        || lane.subs().any(|(node, sub)| {
            sub.parts(&plan.nodes[node]).any(|(plan, lane, optional)| {
                !(optional && lane.failed.is_some()) && has_undone(plan, lane)
            })
        })
}

/// The states of all undos in this lane.
fn undos(plan: &Plan, lane: &Lane) -> Vec<UndoState> {
    let mut found = Vec::new();
    lane.each_undo(plan, &Vec::new(), &mut |_, state| found.push(state));
    found
}

fn is_undo_left(plan: &Plan, lane: &Lane) -> bool {
    undos(plan, lane)
        .iter()
        .any(|state| *state == UndoState::Due || state.is_held())
}

/// Everything that was done after this step has been tried to undo.
fn is_latest(plan: &Plan, lane: &Lane, path: &[(usize, usize)], node: usize) -> bool {
    let at = path.first().map_or(node, |&(node, _)| node);
    for later in at + 1..=lane.done.len() {
        let due = match (lane.done.get(later), lane.sub_at(later)) {
            (Some(Done::Step { undo, .. }), _) => {
                let Node::Step(step) = &plan.nodes[later] else {
                    panic!("no step")
                };
                step.undo.is_some() && undo.state == UndoState::Due
            }
            (_, Some(sub)) => sub
                .parts(&plan.nodes[later])
                .any(|(plan, lane, _)| undos(plan, lane).contains(&UndoState::Due)),
            _ => false,
        };
        if due {
            return false;
        }
    }
    let Some((&(outer, index), rest)) = path.split_first() else {
        return true;
    };
    let sub = lane.sub_at(outer).unwrap();
    is_latest(
        sub.plan(&plan.nodes[outer], index).0,
        &sub.lanes[index],
        rest,
        node,
    )
}

/// The lane did everything, or it is optional and undid everything.
fn is_finished(plan: &Plan, lane: &Lane, optional: bool) -> bool {
    if !lane.is_through(plan) {
        return optional
            && lane.failed.is_some()
            && is_quiet(plan, lane)
            && !is_undo_left(plan, lane);
    }
    lane.done.iter().enumerate().all(|(node, done)| match done {
        Done::Step { .. } => true,
        Done::Lanes { sub, .. } => sub
            .parts(&plan.nodes[node])
            .all(|(p, l, o)| is_finished(p, l, o)),
    })
}

/// Why a move breaks a promise.
fn broken(plan: &Plan, from: &Stand, step: &Move, to: &Stand) -> Option<&'static str> {
    let (state, after, label) = (&from.state, &to.state, step.label);
    let no_path = Vec::new();
    let path = step.at.as_ref().map_or(&no_path, |at| &at.path);
    let (inner, lane) = state.lane(plan, path);
    let halts = state.halts(plan, path);
    match label {
        "began" => {
            if state.paused {
                return Some("a step began in a paused execution");
            }
            if lane.now.held.is_some() {
                return Some("a step that waits for a person began again by itself");
            }
            if !lane.now.unsure && !lane.now.insist && (from.gone || halts) {
                return Some("a step began although the execution is to stop");
            }
            let began_to_undo = |scope: &&[(usize, usize)]| {
                let (plan, lane) = state.lane(plan, scope);
                has_undone(plan, lane)
            };
            if stopping(state, path, plan).iter().any(began_to_undo) {
                return Some("it went on after it began to undo");
            }
        }
        "chose" => {
            if state.paused || halts {
                return Some("a choice was made although the execution is to stop");
            }
        }
        "undo began" => {
            let node = step.at.as_ref()?.node;
            let (Done::Step { undo, .. }, Node::Step(definition)) =
                (&lane.done[node], &inner.nodes[node])
            else {
                return Some("something else than a step was undone");
            };
            if state.paused {
                return Some("an undo began in a paused execution");
            }
            let may_have_happened =
                undo.kind == Some(UndoKind::Repeatable) && undo.used + undo.lost > 0;
            if may_have_happened && definition.undo == Some(UndoKind::Once) {
                return Some(
                    "an undo that may have happened was done again as one that must not be",
                );
            }
            let quiet = |scope: &&[(usize, usize)]| {
                let (plan, lane) = state.lane(plan, scope);
                is_quiet(plan, lane)
            };
            let scopes: Vec<_> = stopping(state, path, plan)
                .into_iter()
                .filter(quiet)
                .collect();
            if scopes.is_empty() {
                return Some("it undid beside a step that is unknown, under way or done in part");
            }
            let in_order = |scope: &&[(usize, usize)]| {
                let (plan, lane) = state.lane(plan, scope);
                is_latest(plan, lane, &path[scope.len()..], node)
            };
            if !scopes.iter().any(in_order) {
                return Some("it undid a step before one that was done later");
            }
        }
        "ended" => {
            let lanes = state.lanes(plan);
            if matches!(after.ended, Some(End::Completed { .. })) {
                if !is_finished(plan, &state.root, false) {
                    return Some("it completed with an unfinished lane");
                }
            } else if state.root.is_through(plan) {
                return Some("everything succeeded, and it did not complete");
            } else if is_undo_left(plan, &state.root) {
                return Some("it ended with a step that is not undone");
            } else if lanes
                .iter()
                .any(|(_, lane, _, _)| lane.now.open || lane.now.unsure)
            {
                return Some("it ended with a step that is under way or unknown");
            }
        }
        _ if step.undo => {
            let node = step.at.as_ref()?.node;
            let undo = |state: &State| match &state.lane(plan, path).1.done[node] {
                Done::Step { undo, .. } => undo.clone(),
                Done::Lanes { .. } => panic!("no step"),
            };
            let lost = matches!(label, "undo accident" | "undo lost");
            let escaped = label == "undo escaped";
            let unknown = escaped || (lost && undo(state).kind == Some(UndoKind::Once));
            if unknown && !undo(after).state.is_held() {
                return Some("an undo nobody knows about does not wait for a person");
            }
            if escaped && !undo(after).unsure {
                return Some("it is not remembered whether the undo may have happened");
            }
            return None;
        }
        "cancel" | "pause" | "resume" | "close" | "consumer lost" | "dropped" | "told child" => {}
        _ => {
            let new = after.lane(plan, path).1;
            let step_only = lane.sub.is_none() && new.sub.is_none();
            if new.at != lane.at && !FORWARD.contains(&label) && step_only {
                return Some("it went on from a step that did not happen");
            }
            if ACCIDENTS.contains(&label) && lane.now.kind != Some(Kind::Stream) {
                let failed = |state: &State| {
                    let lanes = state.lanes(plan);
                    lanes
                        .iter()
                        .filter(|(_, lane, _, _)| lane.failed.is_some())
                        .count()
                };
                if failed(after) > failed(state) {
                    return Some("an accident was taken for a refusal");
                }
                let escaped = label == "escaped";
                let once = matches!(lane.now.kind, Some(Kind::Once | Kind::Child));
                if (once || escaped) && new.now.held.is_none() {
                    return Some("an effect nobody knows about does not wait for a person");
                }
                let rolls_back = matches!(lane.now.kind, Some(Kind::Tx | Kind::Rounds));
                if new.now.unsure != (escaped || lane.now.unsure || !rolls_back) {
                    return Some("it is not remembered whether the effect may have happened");
                }
            }
            if after.root.failed.is_some() && state.root.failed.is_none() {
                let optional = |n: usize| {
                    let (outer, lane) = state.lane(plan, &path[..n]);
                    let (node, index) = path[n];
                    lane.sub_at(node).unwrap().plan(&outer.nodes[node], index).1
                };
                if (0..path.len()).any(optional) {
                    return Some("a refusal in an optional lane undid the execution");
                }
            }
        }
    }
    let refused = |(plan, lane, _, _): &LaneAt<'_>| lane.failed.is_some() && lane.is_through(plan);
    if after.lanes(plan).iter().any(refused) {
        return Some("a lane went on after it was refused");
    }
    if after.cancel.is_none() && after.root.failed.is_none() {
        for (plan, lane, _, _) in after.lanes(plan) {
            for (node, done) in lane.done.iter().enumerate() {
                if let Done::Lanes { sub, .. } = done
                    && !sub
                        .parts(&plan.nodes[node])
                        .all(|(p, l, o)| is_finished(p, l, o))
                {
                    return Some("it passed a node with an unfinished lane");
                }
            }
        }
    }
    None
}

/// Why it is wrong that the execution stands still.
fn stands_wrongly(plan: &Plan, state: &State) -> Option<&'static str> {
    if state.ended.is_some() || state.paused || state.root.is_through(plan) {
        return None;
    }
    let answers = next(plan, state);
    if answers.is_empty() {
        return Some("there is nothing to do and nothing to wait for");
    }
    let has_answer = |path: &[(usize, usize)]| {
        answers.iter().any(|answer| match answer {
            Answer::Run { at, .. }
            | Answer::Undo { at, .. }
            | Answer::Choose { at }
            | Answer::Drop { at }
            | Answer::StopChild { at }
            | Answer::Wait { at, .. }
            | Answer::Busy { at }
            | Answer::UndoBusy { at }
            | Answer::Held { at, .. }
            | Answer::UndoHeld { at }
            | Answer::NoLanes { at } => at.path == path,
            Answer::Paused | Answer::End(_) | Answer::Ended => false,
        })
    };
    let lanes = state.lanes(plan);
    for (inner, lane, path, _) in &lanes {
        if lane.sub.is_none()
            && !lane.is_through(inner)
            && !state.halts(plan, path)
            && !has_answer(path)
        {
            return Some("a lane stands still because of another one");
        }
    }
    if state.cancel.is_some() || state.root.failed.is_some() {
        let waits = lanes
            .iter()
            .any(|(_, lane, _, _)| lane.now.open || lane.now.unsure || lane.now.insist);
        if !is_undo_left(plan, &state.root) && !waits && !matches!(answers[0], Answer::End(_)) {
            return Some("nothing is left to undo, and it does not end");
        }
        let undoes =
            |answer: &Answer| matches!(answer, Answer::Undo { .. } | Answer::UndoBusy { .. });
        let due = undos(plan, &state.root).contains(&UndoState::Due);
        if is_quiet(plan, &state.root) && due && !answers.iter().any(undoes) {
            return Some("it waits for a person before it has tried every undo");
        }
    }
    None
}

// ── The search ──────────────────────────────────────────────────────────

/// What the runner and the steps do without a person, an answer from outside, a
/// lost process, or progress.
const ALONE: [&str; 18] = [
    "began",
    "undo began",
    "refused",
    "temporary",
    "interrupted",
    "unknown",
    "accident",
    "escaped",
    "chose",
    "dropped",
    "told child",
    "undone",
    "undo refused",
    "undo temporary",
    "undo interrupted",
    "undo accident",
    "undo escaped",
    "ended",
];

/// The usual hash is safe against people who choose the keys. Nobody does.
#[derive(Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word))
                .wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
}

/// All states that were found, and how each was found first.
struct Search<S> {
    seen: HashMap<Arc<S>, usize, BuildHasherDefault<Quick>>,
    states: Vec<Arc<S>>,
    from: Vec<Option<(usize, Move)>>,
    /// Which states lead to one without a person giving up.
    back: Vec<Vec<usize>>,
}

type Broken = (String, Vec<&'static str>);

impl<S: Clone + Eq + std::hash::Hash> Search<S> {
    fn new(start: S) -> Self {
        let start = Arc::new(start);
        Self {
            seen: HashMap::from_iter([(start.clone(), 0)]),
            states: vec![start],
            from: vec![None],
            back: vec![Vec::new()],
        }
    }

    fn add(&mut self, from: usize, step: &Move, to: S) -> usize {
        let new = self.states.len();
        let to = Arc::new(to);
        let index = *self.seen.entry(to.clone()).or_insert(new);
        if index == new {
            self.states.push(to);
            self.from.push(Some((from, step.clone())));
            self.back.push(Vec::new());
        }
        if !matches!(
            step.label,
            "close" | "cancel" | "child: close" | "child: cancel"
        ) {
            self.back[index].push(from);
        }
        assert!(
            self.states.len() < 400_000,
            "the states of a definition do not end"
        );
        index
    }

    fn history(&self, mut index: usize) -> Vec<&Move> {
        let mut steps = Vec::new();
        while let Some((from, step)) = &self.from[index] {
            steps.push(step);
            index = *from;
        }
        steps.reverse();
        steps
    }

    fn broken(&self, why: &str, index: usize, last: Option<&Move>) -> Broken {
        let labels = self
            .history(index)
            .into_iter()
            .chain(last)
            .map(|step| step.label);
        (why.to_owned(), labels.collect())
    }

    /// From every state there is a way to an end without closing or cancelling.
    fn stuck(&self, ended: impl Fn(&S) -> Option<bool>) -> Option<Broken> {
        let mut alive: Vec<bool> = self
            .states
            .iter()
            .map(|state| ended(state) == Some(true))
            .collect();
        let mut queue: Vec<usize> = (0..alive.len()).filter(|&index| alive[index]).collect();
        while let Some(index) = queue.pop() {
            for &from in &self.back[index] {
                if !std::mem::replace(&mut alive[from], true) {
                    queue.push(from);
                }
            }
        }
        let stuck =
            (0..alive.len()).find(|&index| !alive[index] && ended(&self.states[index]).is_none());
        stuck.map(|index| self.broken("there is no way to an end", index, None))
    }
}

fn is_good_end(state: &State) -> Option<bool> {
    state
        .ended
        .as_ref()
        .map(|end| !matches!(end, End::Closed { .. }))
}

fn start(plan: &Plan) -> Stand {
    Stand {
        state: State::new(plan, list()).bare(),
        gone: false,
    }
}

fn follow(plan: &Plan, from: &Stand, step: &Move) -> Stand {
    let loses_consumer = matches!(step.label, "consumer lost" | "lost");
    Stand {
        state: from.state.after(plan, step),
        gone: from.gone || from.state.needs_consumer(plan) && loses_consumer,
    }
}

/// The same journal read from its beginning, with attempts counted.
fn fold_again(plans: &[&Plan], history: &[&Move]) -> Option<State> {
    let started = Record::Started(Started {
        plan: plans[0].fingerprint(),
        input: list(),
        key: text(),
        sealed_by: None,
        caller: Caller::new("test"),
        trace: None,
        parent: None,
        restarts: None,
    });
    let mut attempts = BTreeMap::<String, u32>::new();
    let mut positions = BTreeMap::new();
    let mut records = vec![started];
    for step in history {
        for record in &step.records {
            let mut record = record.clone();
            match &mut record {
                Record::Began { step, attempt, .. } => {
                    let count = attempts.entry(step.clone()).or_default();
                    *count += 1;
                    *attempt = *count;
                }
                Record::Succeeded { step, .. } => _ = positions.remove(step),
                _ => {}
            }
            records.push(record);
        }
        if let Some(round) = &step.round {
            positions.insert(round.clone(), attempts[round]);
        }
    }
    let plan = |fingerprint: &str| {
        let plan = plans.iter().find(|plan| plan.fingerprint() == fingerprint);
        plan.map(|plan| Arc::new(Plan::clone(plan)))
    };
    let folded = State::fold(plan, &records, &positions).ok()?;
    assert_eq!(
        folded.plan.fingerprint(),
        plans[plans.len() - 1].fingerprint()
    );
    Some(folded.state.bare())
}

/// Explores one definition; the number of states, or the promise it breaks.
fn explore(plan: &Plan, later: Option<&Plan>) -> Result<usize, Broken> {
    let mut search = Search::new((false, start(plan)));
    let mut alone: Vec<Vec<usize>> = Vec::new();
    let mut index = 0;
    while index < search.states.len() {
        let place = search.states[index].clone();
        let (changed, stand) = (place.0, &place.1);
        let now = if changed { later.unwrap() } else { plan };
        if let Some(why) = stands_wrongly(now, &stand.state) {
            return Err(search.broken(why, index, None));
        }
        let plans = if changed { vec![plan, now] } else { vec![plan] };
        if index % 16 == 0
            && fold_again(&plans, &search.history(index)).as_ref() != Some(&stand.state)
        {
            return Err(search.broken(
                "the journal does not give the same state again",
                index,
                None,
            ));
        }
        alone.push(Vec::new());
        for step in moves(now, stand) {
            let to = follow(now, stand, &step);
            if let Some(why) = broken(now, stand, &step, &to) {
                return Err(search.broken(why, index, Some(&step)));
            }
            let target = search.add(index, &step, (changed, to));
            if ALONE.contains(&step.label) {
                alone[index].push(target);
            }
        }
        if let Some(later) = later
            && !changed
            && stand.state.ended.is_none()
            && let Ok(state) = adopt(
                plan,
                later,
                &stand.state,
                &[],
                &mut Written(&Adoption::default()),
            )
        {
            let records = vec![Record::Adopted {
                plan: later.fingerprint(),
                with: Adoption::default(),
            }];
            let step = Move {
                label: "new definition",
                records,
                ..Move::default()
            };
            let state = state.bare();
            search.add(
                index,
                &step,
                (
                    true,
                    Stand {
                        state,
                        gone: stand.gone,
                    },
                ),
            );
        }
        index += 1;
    }
    if let Some(broken) = search.stuck(|(_, stand)| is_good_end(&stand.state)) {
        return Err(broken);
    }
    // Left alone, it does not go round for ever: it ends, stands or waits.
    let mut into = vec![0usize; alone.len()];
    for targets in &mut alone {
        targets.sort_unstable();
        targets.dedup();
        targets.iter().for_each(|&target| into[target] += 1);
    }
    let mut queue: Vec<usize> = (0..into.len()).filter(|&index| into[index] == 0).collect();
    let mut left = into.len();
    while let Some(index) = queue.pop() {
        left -= 1;
        for &target in &alone[index] {
            into[target] -= 1;
            if into[target] == 0 {
                queue.push(target);
            }
        }
    }
    if left > 0 {
        let index = (0..into.len()).find(|&index| into[index] > 0).unwrap();
        return Err(search.broken("left alone, it goes round for ever", index, None));
    }
    Ok(search.states.len())
}

/// Explores a parent and its child together. The end of the child comes from
/// the journal of the child only.
fn explore_family(parent: &Plan, child: &Plan) -> Result<usize, Broken> {
    let waits = |state: &State| {
        let lanes = state.lanes(parent);
        lanes
            .iter()
            .any(|(_, lane, _, _)| lane.now.open && lane.now.kind == Some(Kind::Child))
    };
    let mut search = Search::new((start(parent), None::<Stand>));
    let mut index = 0;
    while index < search.states.len() {
        let (stand, kid) = Arc::unwrap_or_clone(search.states[index].clone());
        let state = &stand.state;
        for step in moves(parent, &stand) {
            let end = kid.as_ref().and_then(|kid| kid.state.ended.as_ref());
            let comes = match step.label {
                "child completed" => matches!(end, Some(End::Completed { .. })),
                "child failed" => matches!(end, Some(End::Failed(_) | End::Cancelled { .. })),
                "child closed" => matches!(end, Some(End::Closed { .. })),
                _ => true,
            };
            if !comes {
                continue;
            }
            let to = follow(parent, &stand, &step);
            let mut kid = kid.clone();
            if !waits(state) && waits(&to.state) {
                kid = Some(start(child));
            }
            if let Some(kid) = kid.as_mut().filter(|kid| kid.state.ended.is_none()) {
                if step.label == "told child" {
                    let records = vec![Record::Requested {
                        what: Request::Cancel,
                        by: somebody(),
                    }];
                    kid.state = kid.state.after(
                        child,
                        &Move {
                            records,
                            ..Move::default()
                        },
                    );
                }
                if to.state.ended.is_some() {
                    return Err(search.broken(
                        "the parent ended before its child",
                        index,
                        Some(&step),
                    ));
                }
            }
            if let Some(why) = broken(parent, &stand, &step, &to) {
                return Err(search.broken(why, index, Some(&step)));
            }
            search.add(index, &step, (to, kid));
        }
        if let Some(kid) = kid.filter(|kid| kid.state.ended.is_none()) {
            let tells = next(parent, state)
                .iter()
                .any(|answer| matches!(answer, Answer::StopChild { .. }));
            let stops = state.cancel.is_some() || state.root.failed.is_some();
            if waits(state) && stops && kid.state.cancel.is_none() && !tells {
                return Err(search.broken(
                    "the child does not learn that its parent stops",
                    index,
                    None,
                ));
            }
            for mut step in moves(child, &kid) {
                let to = follow(child, &kid, &step);
                if let Some(why) = broken(child, &kid, &step, &to) {
                    return Err(search.broken(why, index, Some(&step)));
                }
                step.label = match step.label {
                    "close" => "child: close",
                    "cancel" => "child: cancel",
                    _ => "child: moved",
                };
                search.add(index, &step, (stand.clone(), Some(to)));
            }
        }
        index += 1;
    }
    match search.stuck(|(stand, _)| is_good_end(&stand.state)) {
        Some(broken) => Err(broken),
        None => Ok(search.states.len()),
    }
}

#[test]
fn stp_001_every_reachable_state_keeps_the_promises() {
    let plans = plans::all();
    let next = AtomicUsize::new(0);
    // The first failure ends the search, also one that is a panic.
    struct Stop<'a>(&'a AtomicUsize);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(usize::MAX / 2, Ordering::Relaxed);
        }
    }
    let threads = std::thread::available_parallelism().map_or(2, usize::from);
    let work = || {
        let _stop = Stop(&next);
        let mut found = Vec::new();
        while let Some((index, (plan, with))) = Some(next.fetch_add(1, Ordering::Relaxed))
            .and_then(|index| plans.get(index).map(|plan| (index, plan)))
        {
            let result = match with {
                With::Nothing => explore(plan, None),
                With::Later(later) => explore(plan, Some(later)),
                With::Child(child) => explore_family(plan, child),
            };
            let is_broken = result.is_err();
            found.push((index, result));
            if is_broken {
                break;
            }
        }
        found
    };
    let mut results: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    results.sort_by_key(|(index, _)| *index);
    let broken: Vec<_> = results
        .iter()
        .filter_map(|(index, result)| Some((index, result.as_ref().err()?)))
        .collect();
    if let Some((index, (why, history))) =
        broken.iter().min_by_key(|(_, (_, history))| history.len())
    {
        let (plan, with) = &plans[**index];
        let with = match with {
            With::Nothing => String::new(),
            With::Later(plan) | With::Child(plan) => format!("with {plan:?}\n"),
        };
        panic!(
            "{} definitions break a promise, one of them ({index}): {why}\n{plan:?}\n{with}{}",
            broken.len(),
            history.join(" → ")
        );
    }
    let states: usize = results
        .iter()
        .map(|(_, result)| result.as_ref().unwrap())
        .sum();
    assert!(states > 1_000_000, "only {states} states were reached");
}
