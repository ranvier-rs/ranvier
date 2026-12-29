//! A journal folded into where the execution stands.

use super::adopt::{Adoption, Misfit, Written, adopt, follow};
use super::plan::{Kind, LanePlan, Node, Plan, Step, UndoKind};
use super::record::{Decision, End, Failed, Record, Request, Started, Then, Time, first_given};
use crate::caller::Actor;
use crate::json::Json;
use std::collections::BTreeMap;
use std::sync::Arc;

/// More lanes than this do not fit into one journal.
pub(crate) const MAX_LANES: usize = 1_000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct State {
    pub(crate) root: Lane,
    pub(crate) cancel: Option<Actor>,
    pub(crate) paused: bool,
    pub(crate) ended: Option<End>,
    /// Answers that came for steps that wait for a signal, by address.
    pub(crate) signals: BTreeMap<String, Json>,
    /// How many other executions it has started for its steps.
    pub(crate) children: u32,
    /// Through how many versions it went on. Names can come again then.
    pub(crate) versions: usize,
}

/// The execution itself, or one of the lanes that run together in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Lane {
    pub(crate) input: Json,
    /// The node it is at, or the number of nodes if it is through.
    pub(crate) at: usize,
    pub(crate) now: Now,
    /// It is to undo what it did. Only for the root and for optional lanes.
    pub(crate) failed: Option<Failed>,
    /// One for every node before `at`.
    pub(crate) done: Vec<Done>,
    /// The lanes of the node it is at.
    pub(crate) sub: Option<Sub>,
}

/// The step a lane is at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Now {
    /// The step that is done instead.
    pub(crate) instead: bool,
    /// It was refused for good. The lane never gets past it, even if a later
    /// definition does not have the step any more.
    pub(crate) refused: bool,
    /// An attempt has begun and has no answer.
    pub(crate) open: bool,
    /// What the attempt began as.
    pub(crate) kind: Option<Kind>,
    /// Attempts that failed since the last progress.
    pub(crate) used: u32,
    /// Runners lost since the last progress.
    pub(crate) lost: u32,
    /// It may have happened.
    pub(crate) unsure: bool,
    /// Waits for a person.
    pub(crate) held: Option<Held>,
    /// A round of a repeated transaction is committed.
    pub(crate) moved: bool,
    /// The child knows that it is to cancel.
    pub(crate) told: bool,
    /// Goes on to its end although the execution is to stop.
    pub(crate) insist: bool,
    pub(crate) attempt: u32,
    pub(crate) key: Option<String>,
    pub(crate) not_before: Option<Time>,
    pub(crate) until: Option<Time>,
    pub(crate) child: Option<String>,
    pub(crate) reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Held {
    Unknown,
    /// The runner died in an attempt that must not be repeated. Its answer may
    /// still come.
    Lost,
    LostRepeatedly,
    Accident,
    Refused,
    /// A repeated transaction is done in part.
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Done {
    Step {
        output: Json,
        instead: bool,
        undo: Undo,
    },
    Lanes {
        output: Json,
        sub: Sub,
    },
}

/// The undo of a step that succeeded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Undo {
    pub(crate) state: UndoState,
    pub(crate) open: bool,
    pub(crate) kind: Option<UndoKind>,
    pub(crate) used: u32,
    pub(crate) lost: u32,
    /// It was a transaction, and what it did may be there all the same.
    pub(crate) unsure: bool,
    pub(crate) attempt: u32,
    pub(crate) key: Option<String>,
    pub(crate) not_before: Option<Time>,
    pub(crate) reason: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum UndoState {
    #[default]
    Due,
    Did,
    /// It did not work, or nobody knows. Waits for a person.
    Held,
    /// The runner died in it. Waits for a person, and its answer may still come.
    Lost,
    /// A person decided to leave the step as it is.
    Waived,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Sub {
    /// The arm that was chosen; `lanes` has one lane then.
    pub(crate) arm: Option<usize>,
    pub(crate) lanes: Vec<Lane>,
}

/// Where a lane is: the nodes and the lanes in them on the way to it.
pub(crate) type Path = Vec<(usize, usize)>;

/// A node of a lane.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct At {
    pub(crate) path: Path,
    pub(crate) node: usize,
}

/// A journal that was read.
#[derive(Clone, Debug)]
pub(crate) struct Folded {
    /// The definition it goes on with.
    pub(crate) plan: Arc<Plan>,
    pub(crate) started: Started,
    pub(crate) state: State,
}

/// A record that cannot follow the ones before it in this definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unfit {
    pub(crate) step: String,
    pub(crate) why: String,
}

impl Sub {
    /// The lanes with their plans, and whether each is optional.
    pub(crate) fn parts<'a>(
        &'a self,
        node: &'a Node,
    ) -> impl DoubleEndedIterator<Item = (&'a Plan, &'a Lane, bool)> {
        self.lanes.iter().enumerate().map(move |(index, lane)| {
            let (plan, optional) = self.plan(node, index);
            (plan, lane, optional)
        })
    }

    pub(crate) fn plan<'a>(&self, node: &'a Node, lane: usize) -> (&'a Plan, bool) {
        let of = |lane: &'a LanePlan| (&lane.plan, lane.optional);
        match node {
            Node::All(all) => of(&all.lanes[lane]),
            Node::Each(each) => of(&each.lane),
            Node::Choose(choose) => (&choose.arms[self.arm.unwrap_or(0)], false),
            Node::Step(_) => unreachable!("a step has no lanes"),
        }
    }

    /// The name of a lane in an address.
    pub(crate) fn name(&self, node: &Node, lane: usize) -> String {
        match node {
            Node::Each(_) => lane.to_string(),
            _ => self.plan(node, lane).0.name.clone(),
        }
    }

    fn find(&self, node: &Node, name: &str) -> Option<usize> {
        match node {
            Node::Each(_) => {
                let index: usize = name.parse().ok()?;
                (index < self.lanes.len() && index.to_string() == name).then_some(index)
            }
            _ => (0..self.lanes.len()).find(|&index| self.plan(node, index).0.name == name),
        }
    }
}

impl Lane {
    /// At its first step, with the lanes that begin there.
    pub(crate) fn new(plan: &Plan, input: Json) -> Self {
        let mut lane = Self {
            input,
            at: 0,
            now: Now::default(),
            failed: None,
            done: Vec::new(),
            sub: None,
        };
        lane.advance(plan);
        lane
    }

    pub(crate) fn is_through(&self, plan: &Plan) -> bool {
        self.at == plan.nodes.len() && !self.now.refused
    }

    /// The step it is at.
    pub(crate) fn step<'a>(&self, plan: &'a Plan) -> Option<&'a Step> {
        match plan.nodes.get(self.at) {
            Some(Node::Step(step)) => Some(step),
            _ => None,
        }
    }

    /// What a node is called now. A step has another name while it is at the
    /// one that is done instead.
    pub(crate) fn name<'a>(&self, plan: &'a Plan, node: usize) -> &'a str {
        match &plan.nodes[node] {
            Node::Step(Step {
                instead: Some(instead),
                ..
            }) if node == self.at && self.now.instead => &instead.name,
            node => node.name(),
        }
    }

    /// The value that goes into a node.
    pub(crate) fn input_of(&self, node: usize) -> &Json {
        match node.checked_sub(1).map(|before| &self.done[before]) {
            None => &self.input,
            Some(Done::Step { output, .. } | Done::Lanes { output, .. }) => output,
        }
    }

    /// The value of the last node that is done.
    pub(crate) fn output(&self) -> &Json {
        self.input_of(self.done.len())
    }

    pub(crate) fn sub_at(&self, node: usize) -> Option<&Sub> {
        match self.done.get(node) {
            Some(Done::Lanes { sub, .. }) => Some(sub),
            Some(Done::Step { .. }) => None,
            None => self.sub.as_ref().filter(|_| node == self.at),
        }
    }

    pub(crate) fn sub_at_mut(&mut self, node: usize) -> Option<&mut Sub> {
        match self.done.get_mut(node) {
            Some(Done::Lanes { sub, .. }) => Some(sub),
            Some(Done::Step { .. }) => None,
            None => self.sub.as_mut().filter(|_| node == self.at),
        }
    }

    /// The lanes of all nodes so far, with the index of the node.
    pub(crate) fn subs(&self) -> impl DoubleEndedIterator<Item = (usize, &Sub)> {
        (0..=self.done.len()).filter_map(|node| self.sub_at(node).map(|sub| (node, sub)))
    }

    /// Passes the nodes whose lanes are all finished. That is not written: it
    /// follows from the records of the lanes.
    pub(crate) fn advance(&mut self, plan: &Plan) {
        while let Some(node) = plan.nodes.get(self.at) {
            if self.sub.is_none() {
                let input = self.output().clone();
                let lanes = match node {
                    Node::Step(_) | Node::Choose(_) => return,
                    Node::All(all) => {
                        let lane = |lane: &LanePlan| Self::new(&lane.plan, input.clone());
                        all.lanes.iter().map(lane).collect()
                    }
                    Node::Each(each) => match input.items() {
                        Some(items) if items.len() <= MAX_LANES => {
                            let lane = |item| Self::new(&each.lane.plan, item);
                            items.into_iter().map(lane).collect()
                        }
                        _ => return,
                    },
                };
                self.sub = Some(Sub { arm: None, lanes });
            }
            let Some(sub) = self.sub.take() else { return };
            if !sub
                .parts(node)
                .all(|(plan, lane, optional)| lane.is_settled(plan, optional))
            {
                self.sub = Some(sub);
                return;
            }
            let output = match node {
                Node::Choose(_) => sub.lanes[0].output().clone(),
                _ => Json::list(
                    sub.parts(node)
                        .map(|(_, lane, optional)| lane.result(lane.output(), optional)),
                ),
            };
            self.done.push(Done::Lanes { output, sub });
            self.at += 1;
        }
    }

    /// What the lane hands on if it has come to this value; for an optional one
    /// that is a `Result`.
    pub(crate) fn result(&self, output: &Json, optional: bool) -> Json {
        match &self.failed {
            _ if !optional => output.clone(),
            Some(failed) => {
                let refusal = serde_json::json!({ "step": failed.step, "reason": failed.reason });
                Json::of(&refusal).expect("two strings").tagged("Err")
            }
            _ => output.tagged("Ok"),
        }
    }

    /// Passes the step it is at.
    fn pass(&mut self, plan: &Plan, output: Json) {
        let instead = self.now.instead;
        self.now = Now::default();
        self.done.push(Done::Step {
            output,
            instead,
            undo: Undo::default(),
        });
        self.at += 1;
        self.advance(plan);
    }

    /// Whoever decides again on a stopped execution takes back that a step goes
    /// on to its end.
    fn calm(&mut self) {
        self.now.insist = false;
        for lane in self.sub.iter_mut().flat_map(|sub| &mut sub.lanes) {
            lane.calm();
        }
    }
}

impl State {
    pub(crate) fn new(plan: &Plan, input: Json) -> Self {
        Self {
            root: Lane::new(plan, input),
            cancel: None,
            paused: false,
            ended: None,
            signals: BTreeMap::new(),
            children: 0,
            versions: 0,
        }
    }

    /// Whether the items of its stream are still to come. Until then it lives
    /// only as long as its consumer.
    pub(crate) fn needs_consumer(&self, plan: &Plan) -> bool {
        plan.stream().is_some_and(|node| self.root.at <= node)
    }

    /// Reads a journal from its beginning. `plan` finds a definition by its
    /// fingerprint: records are read with the one they were written with.
    /// `positions` says in which attempt a repeated transaction last committed a
    /// round, by its address: rounds are not in the journal.
    pub(crate) fn fold<'a>(
        plan: impl Fn(&str) -> Option<Arc<Plan>>,
        records: impl IntoIterator<Item = &'a Record>,
        positions: &BTreeMap<String, u32>,
    ) -> Result<Folded, Unfit> {
        let unfit = |step: &str, why: &str| Unfit {
            step: step.to_owned(),
            why: why.to_owned(),
        };
        let find = |fingerprint: &str| {
            plan(fingerprint).ok_or_else(|| unfit("", "its definition is not known"))
        };
        let mut records: Vec<_> = records.into_iter().collect();
        // A value that a person gave instead of another one takes its place.
        let mut index = 0;
        while let Some(record) = records.get(index) {
            let before = &records[..index];
            let step = record.given_to();
            let step = step.filter(|_| before.iter().any(|record| record.given_to() == step));
            match step.and_then(|step| first_given(before, step)) {
                Some(first) => records[first] = records.remove(index),
                None => index += 1,
            }
        }
        // Positions have the addresses of today.
        let mut later: Vec<&Adoption> = Vec::new();
        for record in &records {
            if let Record::Adopted { with, .. } = record {
                later.push(with);
            }
        }
        let mut later = later.into_iter();
        let mut records = records.into_iter();
        let Some(Record::Started(started)) = records.next() else {
            return Err(unfit("", "it does not begin with a start"));
        };
        let mut plan = find(&started.plan)?;
        let mut state = Self::new(&plan, started.input.clone());
        for record in records {
            if let Record::Adopted { plan: name, with } = record {
                let new = find(name)?;
                let adopted = adopt(&plan, &new, &state, &with.names, &mut Written(with));
                state = adopted.map_err(|Misfit { step, why }| {
                    let why = format!("it was taken over by a definition it does not fit: {why}");
                    Unfit { step, why }
                })?;
                plan = new;
                later.next();
                continue;
            }
            state.apply(&plan, record)?;
            if let Record::Began {
                step,
                attempt,
                how: Kind::Rounds,
                ..
            } = record
                && let now = later
                    .clone()
                    .try_fold(step.clone(), |step, with| follow(&with.names, &step).ok())
                && now.is_some_and(|now| positions.get(&now) == Some(attempt))
            {
                state.progress(&plan, step)?;
            }
        }
        Ok(Folded {
            plan,
            started: started.clone(),
            state,
        })
    }

    pub(crate) fn lane<'a>(
        &'a self,
        plan: &'a Plan,
        path: &[(usize, usize)],
    ) -> (&'a Plan, &'a Lane) {
        path.iter()
            .fold((plan, &self.root), |(plan, lane), &(node, index)| {
                let sub = lane.sub_at(node).expect("a path leads through lanes");
                (sub.plan(&plan.nodes[node], index).0, &sub.lanes[index])
            })
    }

    /// The address of a step, as it is written to the journal.
    pub(crate) fn address(&self, plan: &Plan, at: &At) -> String {
        let mut address = self.lane_address(plan, &at.path);
        let (plan, lane) = self.lane(plan, &at.path);
        address.push_str(lane.name(plan, at.node));
        address
    }

    /// `prepare/payment/`, or nothing for the root.
    fn lane_address(&self, plan: &Plan, path: &[(usize, usize)]) -> String {
        let (mut plan, mut lane, mut address) = (plan, &self.root, String::new());
        for &(node, index) in path {
            let sub = lane.sub_at(node).expect("a path leads through lanes");
            let node = &plan.nodes[node];
            address.push_str(node.name());
            address.push('/');
            address.push_str(&sub.name(node, index));
            address.push('/');
            (plan, lane) = (sub.plan(node, index).0, &sub.lanes[index]);
        }
        address
    }

    /// The nearest optional lane around a step: how far a refusal reaches.
    pub(crate) fn scope(&self, plan: &Plan, path: &[(usize, usize)]) -> Option<String> {
        (1..=path.len()).rev().find_map(|length| {
            let (node, index) = path[length - 1];
            let (outer, lane) = self.lane(plan, &path[..length - 1]);
            let optional = lane.sub_at(node)?.plan(&outer.nodes[node], index).1;
            optional.then(|| {
                let mut address = self.lane_address(plan, &path[..length]);
                address.pop();
                address
            })
        })
    }

    /// The path to a lane whose address this is, and what is left of the
    /// address: the name of a node.
    fn find<'n>(&self, plan: &Plan, address: &'n str) -> Option<(Path, Option<&'n str>)> {
        let (mut plan, mut lane, mut path) = (plan, &self.root, Path::new());
        let mut names = address.split('/');
        while let Some(name) = names.next() {
            let Some(inner) = names.next() else {
                return Some((path, Some(name)));
            };
            let node = plan.nodes.iter().position(|node| node.name() == name)?;
            let sub = lane.sub_at(node)?;
            let index = sub.find(&plan.nodes[node], inner)?;
            path.push((node, index));
            (plan, lane) = (sub.plan(&plan.nodes[node], index).0, &sub.lanes[index]);
        }
        Some((path, None))
    }

    /// Changes the lane at the end of a path, and passes the nodes that are
    /// finished by it on the way back.
    fn change<T>(
        lane: &mut Lane,
        plan: &Plan,
        path: &[(usize, usize)],
        change: impl FnOnce(&mut Lane, &Plan) -> T,
    ) -> T {
        let Some((&(node, index), rest)) = path.split_first() else {
            return change(lane, plan);
        };
        let sub = lane.sub_at_mut(node).expect("a path leads through lanes");
        let inner = sub.plan(&plan.nodes[node], index).0;
        let result = Self::change(&mut sub.lanes[index], inner, rest, change);
        if node == lane.at {
            lane.advance(plan);
        }
        result
    }

    /// Takes the next record. What a record means does not depend on what the
    /// definition says about its step, only on names and on the shape.
    pub(crate) fn apply(&mut self, plan: &Plan, record: &Record) -> Result<(), Unfit> {
        let unfit = |step: &str, why: &str| Unfit {
            step: step.to_owned(),
            why: why.to_owned(),
        };
        if self.ended.is_some() {
            return match record {
                Record::Late { .. }
                | Record::Proposed { .. }
                | Record::Rejected { .. }
                | Record::Restarted { .. } => Ok(()),
                Record::Unread(why) => Err(unfit("", why)),
                _ => Err(unfit("", "the execution has ended")),
            };
        }
        match record {
            Record::Started(_) => return Err(unfit("", "started twice")),
            Record::Ended(end) => self.ended = Some(end.clone()),
            Record::Requested {
                what: Request::Cancel,
                by,
            } => {
                self.cancel.get_or_insert_with(|| by.clone());
                self.paused = false;
                self.root.calm();
            }
            Record::Requested { what, .. } => self.paused = *what == Request::Pause,
            Record::Signalled { step, value, by } => {
                let answer = serde_json::json!({ "value": value, "by": by });
                let answer = Json::of(&answer).map_err(|_| unfit(step, "an answer is no JSON"))?;
                self.signals.entry(step.clone()).or_insert(answer);
            }
            Record::Adopted { .. } => return Err(unfit("", "only a journal that is read adopts")),
            Record::Unread(why) => return Err(unfit("", why)),
            Record::Restarted { .. } => return Err(unfit("", "done again before its end")),
            Record::Late { .. } | Record::Proposed { .. } | Record::Rejected { .. } => {}
            Record::Chose { step, arm } => self.chose(plan, step, arm)?,
            Record::Settled {
                step,
                undo: false,
                decision,
                ..
            } => {
                if self.now_mut(plan, step)?.open {
                    return Err(unfit(step, "settled in the middle of an attempt"));
                }
                match decision {
                    Decision::Happened { value } => {
                        let value = value.clone().unwrap_or_else(Json::null);
                        self.pass(plan, step, value)?;
                    }
                    Decision::DidNotHappen { then } => {
                        let then = then
                            .as_ref()
                            .ok_or_else(|| unfit(step, "nothing follows"))?;
                        self.refuse(plan, step, "a person decided that it did not happen", then)?;
                    }
                    Decision::RunAgain { finish } => {
                        let now = self.now_mut(plan, step)?;
                        now.held = None;
                        now.used = 0;
                        now.lost = 0;
                        now.not_before = None;
                        now.insist = *finish;
                    }
                }
            }
            Record::Settled {
                step,
                undo: true,
                decision,
                ..
            } => {
                self.undo_mut(plan, step, |undo| match decision {
                    Decision::Happened { .. } => undo.close(UndoState::Did),
                    Decision::DidNotHappen { .. } => undo.close(UndoState::Waived),
                    Decision::RunAgain { .. } => undo.close(UndoState::Due),
                })?;
            }
            Record::Began {
                step,
                attempt,
                how,
                key,
                until,
                child,
            } => {
                let now = self.now_mut(plan, step)?;
                if now.open || now.held.is_some() {
                    return Err(unfit(step, "began twice"));
                }
                now.open = true;
                now.kind = Some(*how);
                now.attempt = *attempt;
                now.key.get_or_insert_with(|| key.clone());
                now.not_before = None;
                now.until = *until;
                now.child.clone_from(child);
                self.children += u32::from(child.is_some());
            }
            Record::ToldChild { step } => self.now_mut(plan, step)?.told = true,
            Record::Succeeded { step, value } => {
                self.close(plan, step)?;
                self.pass(plan, step, value.clone())?;
            }
            Record::Refused { step, reason, then } => {
                self.close(plan, step)?;
                self.refuse(plan, step, reason, then)?;
            }
            Record::Unknown { step, reason, then } => {
                let now = self.close(plan, step)?;
                let surely_rolled_back = matches!(now.kind, Some(Kind::Tx | Kind::Rounds));
                now.unsure |= !surely_rolled_back;
                now.told = false;
                now.reason = Some(reason.clone());
                match then {
                    Then::Again { at } => {
                        now.used += 1;
                        now.not_before = Some(*at);
                    }
                    _ if matches!(now.kind, Some(Kind::Once | Kind::Child)) => {
                        now.held = Some(Held::Unknown)
                    }
                    _ => now.held = Some(Held::Accident),
                }
            }
            Record::Escaped { step, undo, reason } if *undo => {
                self.undo_mut(plan, step, |undo| {
                    undo.fail(&Then::Hold, UndoState::Held);
                    undo.unsure = true;
                    undo.reason = Some(reason.clone());
                })?;
            }
            Record::Escaped { step, reason, .. } => {
                let now = self.close(plan, step)?;
                now.unsure = true;
                now.held = Some(Held::Unknown);
                now.reason = Some(reason.clone());
            }
            Record::Interrupted { step } => {
                self.close(plan, step)?;
            }
            Record::Lost { step, then, .. } => {
                let now = self.close(plan, step)?;
                now.reason = Some("the runner was lost".to_owned());
                match now.kind {
                    Some(Kind::Once) => {
                        now.unsure = true;
                        now.held = Some(Held::Lost);
                    }
                    // The execution is cancelled by the next record.
                    Some(Kind::Stream) => {}
                    kind => {
                        now.unsure |= kind == Some(Kind::Repeatable);
                        now.lost += 1;
                        match then {
                            Then::Again { at } => now.not_before = Some(*at),
                            _ => now.held = Some(Held::LostRepeatedly),
                        }
                    }
                }
            }
            Record::UndoBegan {
                step,
                attempt,
                how,
                key,
            } => self.undo_mut(plan, step, |undo| {
                undo.open = true;
                undo.kind = Some(*how);
                undo.attempt = *attempt;
                undo.key.get_or_insert_with(|| key.clone());
                undo.not_before = None;
            })?,
            Record::UndoSucceeded { step } => {
                self.undo_mut(plan, step, |undo| undo.close(UndoState::Did))?
            }
            Record::UndoRefused { step, reason, then }
            | Record::UndoUnknown { step, reason, then } => {
                self.undo_mut(plan, step, |undo| {
                    undo.fail(then, UndoState::Held);
                    undo.used += u32::from(undo.state == UndoState::Due);
                    undo.reason = Some(reason.clone());
                })?;
            }
            Record::UndoInterrupted { step } => {
                self.undo_mut(plan, step, |undo| undo.open = false)?
            }
            Record::UndoLost { step, then, .. } => self.undo_mut(plan, step, |undo| {
                undo.fail(then, UndoState::Lost);
                undo.lost += u32::from(undo.state == UndoState::Due);
                undo.reason = Some("the runner was lost".to_owned());
            })?,
        }
        Ok(())
    }

    /// A round is committed: its step counts its attempts anew, and it can no
    /// longer be said that it did not happen.
    pub(crate) fn progress(&mut self, plan: &Plan, step: &str) -> Result<(), Unfit> {
        let now = self.now_mut(plan, step)?;
        now.moved = true;
        now.used = 0;
        now.lost = 0;
        Ok(())
    }

    fn chose(&mut self, plan: &Plan, address: &str, arm: &str) -> Result<(), Unfit> {
        let unfit = |why: &str| Unfit {
            step: address.to_owned(),
            why: why.to_owned(),
        };
        let (path, name) = self
            .find(plan, address)
            .ok_or_else(|| unfit("no such step"))?;
        Self::change(&mut self.root, plan, &path, |lane, plan| {
            let node = plan
                .nodes
                .get(lane.at)
                .filter(|node| Some(node.name()) == name);
            let (Some(Node::Choose(choose)), None) = (node, &lane.sub) else {
                return Err(unfit("nothing to choose here"));
            };
            let arm = choose.arms.iter().position(|plan| plan.name == arm);
            let arm = arm.ok_or_else(|| unfit("no such arm"))?;
            let first = Lane::new(&choose.arms[arm], lane.output().clone());
            lane.sub = Some(Sub {
                arm: Some(arm),
                lanes: vec![first],
            });
            lane.advance(plan);
            Ok(())
        })
    }

    /// The step with this address, if a lane has come to it. After a refusal it
    /// is not the step any more that is done instead, nor the other way round:
    /// the attempts of both have the same numbers.
    pub(crate) fn at(&self, plan: &Plan, address: &str) -> Option<At> {
        let (path, name) = self.find(plan, address)?;
        let (plan, lane) = self.lane(plan, &path);
        let mut nodes = 0..plan.nodes.len().min(lane.at + 1);
        let node = nodes.find(|&node| Some(lane.name(plan, node)) == name)?;
        Some(At { path, node })
    }

    /// The lane that is at the step with this address.
    fn path_to(&self, plan: &Plan, address: &str) -> Result<Path, Unfit> {
        let unfit = |why: &str| Unfit {
            step: address.to_owned(),
            why: why.to_owned(),
        };
        let (path, name) = self
            .find(plan, address)
            .ok_or_else(|| unfit("no such step"))?;
        let (plan, lane) = self.lane(plan, &path);
        if lane.step(plan).is_some() && Some(lane.name(plan, lane.at)) == name {
            Ok(path)
        } else {
            Err(unfit("not the step it is at"))
        }
    }

    fn now_mut(&mut self, plan: &Plan, address: &str) -> Result<&mut Now, Unfit> {
        let path = self.path_to(plan, address)?;
        let lane = path.iter().fold(&mut self.root, |lane, &(node, index)| {
            &mut lane
                .sub_at_mut(node)
                .expect("a path leads through lanes")
                .lanes[index]
        });
        Ok(&mut lane.now)
    }

    /// The attempt has its answer. An answer that comes after the runner was
    /// taken for dead is as good, as long as nobody has decided without it.
    fn close(&mut self, plan: &Plan, address: &str) -> Result<&mut Now, Unfit> {
        let now = self.now_mut(plan, address)?;
        if !now.open && now.held != Some(Held::Lost) {
            return Err(Unfit {
                step: address.to_owned(),
                why: "no attempt has begun".to_owned(),
            });
        }
        now.open = false;
        now.held = None;
        Ok(now)
    }

    fn pass(&mut self, plan: &Plan, address: &str, value: Json) -> Result<(), Unfit> {
        let path = self.path_to(plan, address)?;
        Self::change(&mut self.root, plan, &path, |lane, plan| {
            lane.pass(plan, value)
        });
        Ok(())
    }

    /// The step surely did not happen.
    fn refuse(
        &mut self,
        plan: &Plan,
        address: &str,
        reason: &str,
        then: &Then,
    ) -> Result<(), Unfit> {
        let now = self.now_mut(plan, address)?;
        now.told = false;
        match then {
            Then::Again { at } => {
                now.used += 1;
                now.unsure = false;
                now.not_before = Some(*at);
                now.reason = Some(reason.to_owned());
            }
            Then::Instead => {
                *now = Now {
                    instead: true,
                    ..Now::default()
                }
            }
            Then::Hold if now.moved => {
                now.used = 0;
                now.held = Some(Held::Partial);
                now.reason = Some(reason.to_owned());
            }
            Then::Hold => {
                *now = Now {
                    instead: now.instead,
                    kind: now.kind,
                    held: Some(Held::Refused),
                    attempt: now.attempt,
                    key: now.key.take(),
                    reason: Some(reason.to_owned()),
                    ..Now::default()
                };
            }
            Then::Undo { lane, cause } => {
                *now = Now {
                    refused: true,
                    ..Now::default()
                };
                let failed = Failed {
                    step: address.to_owned(),
                    cause: *cause,
                    reason: reason.to_owned(),
                };
                let path = match lane {
                    // What was written first is the cause of the end.
                    None if self.cancel.is_some() => return Ok(()),
                    None => Path::new(),
                    Some(lane) => match self.find(plan, lane) {
                        Some((path, None)) => path,
                        _ => {
                            return Err(Unfit {
                                step: address.to_owned(),
                                why: "no such lane".to_owned(),
                            });
                        }
                    },
                };
                Self::change(&mut self.root, plan, &path, |lane, _| {
                    lane.failed.get_or_insert(failed);
                });
            }
        }
        Ok(())
    }

    fn undo_mut(
        &mut self,
        plan: &Plan,
        address: &str,
        change: impl FnOnce(&mut Undo),
    ) -> Result<(), Unfit> {
        let unfit = |why: &str| Unfit {
            step: address.to_owned(),
            why: why.to_owned(),
        };
        let (path, name) = self
            .find(plan, address)
            .ok_or_else(|| unfit("no such step"))?;
        Self::change(&mut self.root, plan, &path, |lane, plan| {
            let node = plan.nodes.iter().position(|node| Some(node.name()) == name);
            match node.and_then(|node| lane.done.get_mut(node)) {
                Some(Done::Step { undo, .. }) => {
                    change(undo);
                    Ok(())
                }
                _ => Err(unfit("the step to undo is not done")),
            }
        })
    }
}

impl UndoState {
    /// Waits for a person.
    pub(crate) fn is_held(self) -> bool {
        matches!(self, Self::Held | Self::Lost)
    }
}

impl Undo {
    fn close(&mut self, state: UndoState) {
        *self = Self {
            state,
            attempt: self.attempt,
            key: self.key.take(),
            ..Self::default()
        };
    }

    fn fail(&mut self, then: &Then, held: UndoState) {
        match then {
            Then::Again { at } => {
                self.state = UndoState::Due;
                self.open = false;
                self.not_before = Some(*at);
            }
            _ => {
                // Whether a person may have it repeated depends on what it was.
                let (kind, unsure) = (self.kind, self.unsure);
                self.close(held);
                (self.kind, self.unsure) = (kind, unsure);
            }
        }
    }
}
