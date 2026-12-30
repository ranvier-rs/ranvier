//! Whether an execution can go on with another definition. What has happened is
//! fixed; what has not begun may be anything.

use super::plan::{LanePlan, Node, Plan, Step};
use super::state::{Done, Lane, Now, State, Sub, Undo, UndoState};
use crate::json::Json;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What changes for an execution with its new definition. It is in the journal:
/// whoever reads that later needs none of the code that has changed the values.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Adoption {
    /// The names of the steps, from version to version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) names: Vec<Names>,
    /// What the execution would have been started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) input: Option<Json>,
    /// Other results of steps that are done, by their new address, and those of
    /// the steps that were inserted before the place where the execution is.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) values: BTreeMap<String, Json>,
}

impl Adoption {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// How the names of one version become those of the next. An address can have a
/// `*` in the place of the number of a lane.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Names {
    /// New names, by the address in the version before.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) renamed: BTreeMap<String, String>,
    /// Addresses in the version before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) removed: Vec<String>,
    /// Addresses in the version after.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) inserted: Vec<String>,
}

/// Whether an address is the one that is meant.
pub(crate) fn is_meant(meant: &str, address: &str) -> bool {
    let (mut meant, mut names) = (meant.split('/'), address.split('/'));
    loop {
        match (meant.next(), names.next()) {
            (None, None) => return true,
            (Some("*"), Some(name)) if name == "*" || name.parse::<usize>().is_ok() => {}
            (Some(one), Some(other)) if one == other => {}
            _ => return false,
        }
    }
}

impl Names {
    /// The address in the next version, or nothing if the step is gone.
    pub(crate) fn follow(&self, address: &str) -> Option<String> {
        if self.removed.iter().any(|gone| is_meant(gone, address)) {
            return None;
        }
        let ends = address.match_indices('/').map(|(end, _)| end);
        let mut start = 0;
        let mut after = String::with_capacity(address.len());
        for end in ends.chain([address.len()]) {
            let renamed = self.renamed.iter();
            let mut renamed = renamed.filter(|(meant, _)| is_meant(meant, &address[..end]));
            after.push_str(
                renamed
                    .next()
                    .map_or(&address[start..end], |(_, name)| name),
            );
            after.push_str(if end < address.len() { "/" } else { "" });
            start = end + 1;
        }
        Some(after)
    }
}

/// The address after all versions, or in which of them the step was removed.
pub(crate) fn follow(names: &[Names], address: &str) -> Result<String, usize> {
    let mut address = address.to_owned();
    for (version, names) in names.iter().enumerate() {
        address = names.follow(&address).ok_or(version)?;
    }
    Ok(address)
}

/// The version that has inserted the step with this address, which is that after
/// all versions, and the address it had then.
fn inserted(names: &[Names], address: &str) -> Option<(usize, String)> {
    names.iter().enumerate().rev().find_map(|(version, own)| {
        let mut meant = own.inserted.iter().filter(|meant| {
            let last = follow(&names[version + 1..], meant);
            last.is_ok_and(|last| is_meant(&last, address))
        });
        // A new name does not change how deep a step is.
        let numbered = |(name, now): (&str, &str)| if name == "*" { now } else { name }.to_owned();
        let of = |meant: &String| {
            let names = meant.split('/').zip(address.split('/')).map(numbered);
            (version, names.collect::<Vec<_>>().join("/"))
        };
        meant.next().map(of)
    })
}

/// A value in every version on the way, the oldest first.
pub(crate) type Versions = Vec<Json>;

/// Where the values of the new definition come from. Addresses are those of the
/// old definition (`old`) and of the new one (`new`). An error says why there is
/// no value.
pub(crate) trait Values {
    fn input(&mut self, input: &Json) -> Result<Versions, String>;
    /// The result of a step that is done.
    fn passed(&mut self, old: &str, new: &str, output: &Json) -> Result<Versions, String>;
    /// The same for a step that is gone since `version`. Until then the next
    /// step gets its result.
    fn removed(
        &mut self,
        old: &str,
        version: usize,
        output: &Json,
        value: &mut Versions,
    ) -> Result<(), String>;
    /// The result of a step that was inserted, by the version that did it and
    /// what that calls it. Before that the next step gets the value as it is.
    fn inserted(
        &mut self,
        by: (usize, &str),
        new: &str,
        value: &mut Versions,
    ) -> Result<(), String>;
}

/// The values as they were written down when the execution was adopted: only the
/// last version is left of them.
pub(crate) struct Written<'a>(pub(crate) &'a Adoption);

impl Values for Written<'_> {
    fn input(&mut self, input: &Json) -> Result<Versions, String> {
        Ok(vec![self.0.input.as_ref().unwrap_or(input).clone()])
    }

    fn passed(&mut self, _: &str, new: &str, output: &Json) -> Result<Versions, String> {
        Ok(vec![self.0.values.get(new).unwrap_or(output).clone()])
    }

    fn removed(&mut self, _: &str, _: usize, _: &Json, _: &mut Versions) -> Result<(), String> {
        Ok(())
    }

    fn inserted(
        &mut self,
        _: (usize, &str),
        new: &str,
        value: &mut Versions,
    ) -> Result<(), String> {
        let written = self.0.values.get(new);
        *value = vec![written.ok_or("its result is not in the journal")?.clone()];
        Ok(())
    }
}

/// What stands in the way of the new definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Misfit {
    /// The address in the old definition; empty for the execution itself.
    pub(crate) step: String,
    pub(crate) why: String,
}

impl Misfit {
    pub(crate) fn new(step: &str, why: impl Into<String>) -> Self {
        Self {
            step: step.to_owned(),
            why: why.into(),
        }
    }
}

pub(crate) const PART: &str = "it is done in part, and the new definition is without it";
const NO_UNDO: &str = "it may have to be undone, and the new definition is without it";
const GONE: &str = "it is done or under way, and the new definition does not have it there";
const KIND: &str = "it is under way, and the new definition has another kind of step";
const UNDO: &str = "it is done, and only one of the definitions has an undo for it";
const LANES: &str = "its lanes have begun, and the new definition has others";
const LONGER: &str = "this lane is finished, and the new definition has more steps in it";

/// The execution in the new definition, or what stands in the way. The records
/// before are never changed: whoever reads the journal comes by here again.
pub(crate) fn adopt(
    old: &Plan,
    new: &Plan,
    state: &State,
    names: &[Names],
    values: &mut impl Values,
) -> Result<State, Misfit> {
    let input = values.input(&state.root.input);
    let input = input.map_err(|why| Misfit::new("", why))?;
    let mut walk = Walk { names, values };
    let root = Place { old, new, at: "" };
    let mut adopted = state.clone();
    adopted.root = walk.lane(&root, "", &state.root, input)?.0;
    adopted.versions += names.len();
    adopted.signals = BTreeMap::new();
    for (step, answer) in &state.signals {
        if let Ok(step) = follow(names, step) {
            adopted.signals.insert(step, answer.clone());
        }
    }
    adopted.root.advance_all(new);
    Ok(adopted)
}

/// A lane in both definitions, and its old address with a `/` at the end.
struct Place<'a> {
    old: &'a Plan,
    new: &'a Plan,
    at: &'a str,
}

struct Walk<'a, V> {
    names: &'a [Names],
    values: &'a mut V,
}

fn last(value: &Versions) -> &Json {
    value.last().expect("there is a last version")
}

impl<V: Values> Walk<'_, V> {
    /// A lane, and the value it has come to. `to` is its new address.
    fn lane(
        &mut self,
        place: &Place<'_>,
        to: &str,
        lane: &Lane,
        input: Versions,
    ) -> Result<(Lane, Versions), Misfit> {
        let mut value = input;
        let mut adopted = Lane {
            input: last(&value).clone(),
            at: 0,
            now: lane.now.clone(),
            failed: lane.failed.clone(),
            done: Vec::new(),
            sub: None,
        };
        for (node, done) in lane.done.iter().enumerate() {
            let old = &place.old.nodes[node];
            let from = format!("{}{}", place.at, old.name());
            let gone = |why: String| Misfit::new(&from, why);
            let (Done::Step { output, .. } | Done::Lanes { output, .. }) = done;
            if let Err(version) = follow(self.names, &from) {
                if old.has_undo() {
                    return Err(gone(NO_UNDO.to_owned()));
                }
                let removed = self.values.removed(&from, version, output, &mut value);
                removed.map_err(gone)?;
                continue;
            }
            let new = self.come_to(place, to, &from, &mut adopted, &mut value)?;
            let done = match done {
                Done::Step {
                    output,
                    undo,
                    instead,
                } => {
                    self.is_same_step(place, node, new, *instead, &from)?;
                    let (Node::Step(old), Node::Step(new)) = (old, new) else {
                        return Err(gone(GONE.to_owned()));
                    };
                    if old.undo.is_some() != new.undo.is_some() {
                        return Err(gone(UNDO.to_owned()));
                    }
                    let in_the_middle = undo.kind.is_some() && undo.state == UndoState::Due;
                    if in_the_middle && undo.kind != new.undo {
                        return Err(gone(KIND.to_owned()));
                    }
                    let name = format!("{to}{}", new.name);
                    value = self.values.passed(&from, &name, output).map_err(gone)?;
                    Done::Step {
                        output: last(&value).clone(),
                        instead: *instead,
                        undo: undo.clone(),
                    }
                }
                Done::Lanes { sub: lanes, .. } => {
                    let sub;
                    (sub, value) = self.lanes((old, new), &from, to, lanes, &value)?;
                    let output = last(&value).clone();
                    Done::Lanes { output, sub }
                }
            };
            adopted.done.push(done);
            adopted.at += 1;
        }
        self.under_way(place, to, lane, &mut adopted, &mut value)?;
        Ok((adopted, value))
    }

    /// The node that a lane is at, if anything has happened there.
    fn under_way(
        &mut self,
        place: &Place<'_>,
        to: &str,
        lane: &Lane,
        adopted: &mut Lane,
        value: &mut Versions,
    ) -> Result<(), Misfit> {
        let Some(node) = place.old.nodes.get(lane.at) else {
            return Ok(());
        };
        let now = &lane.now;
        let from = format!("{}{}", place.at, node.name());
        if let Some(sub) = &lane.sub {
            let has_begun = |(plan, lane, _): (&Plan, &Lane, bool)| {
                *lane != Lane::new(plan, lane.input.clone())
            };
            if sub.arm.is_none() && !sub.parts(node).any(has_begun) {
                return Ok(());
            }
            let new = self.come_to(place, to, &from, adopted, value)?;
            let lanes = self.lanes((node, new), &from, to, sub, value)?;
            adopted.sub = Some(lanes.0);
            return Ok(());
        }
        if now.refused || now.kind.is_none() && !now.instead {
            return Ok(());
        }
        if follow(self.names, &from).is_err() {
            // Whether it happened or not, its effect was to be left as it is.
            let why = match now {
                _ if node.has_undo() => NO_UNDO,
                Now { moved: true, .. } => PART,
                Now { child: Some(_), .. } => "its execution goes on, and nobody would wait for it",
                _ => {
                    adopted.now = Now::default();
                    return Ok(());
                }
            };
            return Err(Misfit::new(&from, why));
        }
        let new = self.come_to(place, to, &from, adopted, value)?;
        self.is_same_step(place, lane.at, new, now.instead, &from)?;
        let in_the_middle = now.open || now.unsure || now.moved;
        let kind = match new {
            Node::Step(new) => Some(new.kind(now.instead)),
            _ => None,
        };
        if in_the_middle && now.kind != kind {
            return Err(Misfit::new(&from, KIND));
        }
        Ok(())
    }

    /// The new node for one that is done or under way. Steps that were inserted
    /// before it are passed.
    fn come_to<'p>(
        &mut self,
        place: &Place<'p>,
        to: &str,
        from: &str,
        adopted: &mut Lane,
        value: &mut Versions,
    ) -> Result<&'p Node, Misfit> {
        let gone = || Misfit::new(from, GONE);
        let new = follow(self.names, from).map_err(|_| gone())?;
        let new = new.rsplit('/').next().unwrap_or_default();
        self.pass_inserted(place.new, to, Some(new), adopted, value)?;
        let node = place.new.nodes.get(adopted.at);
        node.filter(|node| node.name() == new).ok_or_else(gone)
    }

    /// Passes steps that were inserted, up to the node with this name.
    fn pass_inserted(
        &mut self,
        plan: &Plan,
        to: &str,
        until: Option<&str>,
        adopted: &mut Lane,
        value: &mut Versions,
    ) -> Result<(), Misfit> {
        while let Some(Node::Step(step)) = plan.nodes.get(adopted.at)
            && Some(&*step.name) != until
        {
            let name = format!("{to}{}", step.name);
            let Some((version, then)) = inserted(self.names, &name) else {
                break;
            };
            let passed = self.values.inserted((version, &then), &name, value);
            passed.map_err(|why| Misfit::new(&name, why))?;
            adopted.done.push(Done::Step {
                output: last(value).clone(),
                instead: false,
                // It was never done.
                undo: Undo {
                    state: UndoState::Did,
                    ..Undo::default()
                },
            });
            adopted.at += 1;
        }
        Ok(())
    }

    /// Whether the new node is the same step, and still has the step that was
    /// done instead.
    fn is_same_step(
        &self,
        place: &Place<'_>,
        node: usize,
        new: &Node,
        instead: bool,
        from: &str,
    ) -> Result<(), Misfit> {
        let name = |step: &Step| step.instead.as_ref().map(|instead| instead.name.clone());
        let is_same = match (&place.old.nodes[node], new) {
            (Node::Step(old), Node::Step(new)) if instead => {
                let old = name(old).and_then(|old| {
                    let old = follow(self.names, &format!("{}{old}", place.at)).ok()?;
                    old.rsplit('/').next().map(str::to_owned)
                });
                old.is_some() && old == name(new)
            }
            (Node::Step(_), Node::Step(_)) => true,
            _ => false,
        };
        is_same.then_some(()).ok_or_else(|| Misfit::new(from, GONE))
    }

    /// The lanes of a node, and the value they give together if all of them are
    /// finished. `to` is the new address of the lane around them.
    fn lanes(
        &mut self,
        (old, new): (&Node, &Node),
        from: &str,
        to: &str,
        sub: &Sub,
        value: &Versions,
    ) -> Result<(Sub, Versions), Misfit> {
        let misfit = |why: &str| Misfit::new(from, why);
        let named = |lane: &Plan| {
            let lane = follow(self.names, &format!("{from}/{}", lane.name)).ok()?;
            lane.rsplit('/').next().map(str::to_owned)
        };
        let mut arm = None;
        let is_same = match (old, new) {
            (Node::All(old), Node::All(new)) => {
                let is_same = |(old, new): (&LanePlan, &LanePlan)| {
                    old.optional == new.optional
                        && named(&old.plan).as_ref() == Some(&new.plan.name)
                };
                old.lanes.len() == new.lanes.len() && old.lanes.iter().zip(&new.lanes).all(is_same)
            }
            (Node::Each(old), Node::Each(new)) => old.lane.optional == new.lane.optional,
            (Node::Choose(old), Node::Choose(new)) => {
                let chosen = named(&old.arms[sub.arm.unwrap_or(0)]);
                arm = new
                    .arms
                    .iter()
                    .position(|arm| Some(&arm.name) == chosen.as_ref());
                arm.is_some()
            }
            _ => false,
        };
        if !is_same {
            return Err(misfit(LANES));
        }
        let count = sub.lanes.len();
        let inputs = match old {
            Node::Each(_) => {
                let items = |value: &Json| value.items().filter(|items| items.len() == count);
                let versions: Option<Vec<_>> = value.iter().map(items).collect();
                let versions = versions.ok_or_else(|| {
                    misfit("its list has another number of items in the new version")
                })?;
                let of = |items: &Vec<Json>, index: usize| items[index].clone();
                let lane = |index| versions.iter().map(|items| of(items, index)).collect();
                (0..count).map(lane).collect()
            }
            _ => vec![value.clone(); count],
        };
        let mut adopted = Sub {
            arm,
            lanes: Vec::new(),
        };
        let mut results: Vec<Vec<Json>> = vec![Vec::new(); value.len()];
        for (index, ((plan, lane, optional), input)) in sub.parts(old).zip(inputs).enumerate() {
            let later = adopted.plan(new, index).0;
            let at = format!("{from}/{}/", sub.name(old, index));
            let new_at = format!("{to}{}/{}/", new.name(), adopted.name(new, index));
            let place = Place {
                old: plan,
                new: later,
                at: &at,
            };
            let (mut one, mut value) = self.lane(&place, &new_at, lane, input)?;
            // What a finished lane has handed on is used already.
            if lane.is_through(plan) {
                self.pass_inserted(later, &new_at, None, &mut one, &mut value)?;
                if one.at != later.nodes.len() {
                    return Err(misfit(LONGER));
                }
            }
            for (results, value) in results.iter_mut().zip(&value) {
                results.push(one.result(value, optional));
            }
            adopted.lanes.push(one);
        }
        let together = |lanes: Vec<Json>| match new {
            Node::Choose(_) => lanes.into_iter().next().expect("an arm was chosen"),
            _ => Json::list(lanes),
        };
        Ok((adopted, results.into_iter().map(together).collect()))
    }
}

impl Node {
    /// Whether something in it can be undone.
    fn has_undo(&self) -> bool {
        self.steps().iter().any(|step| step.undo.is_some())
    }
}

impl Lane {
    fn advance_all(&mut self, plan: &Plan) {
        for (index, node) in plan.nodes.iter().enumerate() {
            if let Some(sub) = self.sub_at_mut(index) {
                for lane in 0..sub.lanes.len() {
                    let inner = sub.plan(node, lane).0;
                    sub.lanes[lane].advance_all(inner);
                }
            }
        }
        self.advance(plan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(renamed: &[(&str, &str)], removed: &[&str], inserted: &[&str]) -> Names {
        let owned = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        Names {
            renamed: renamed
                .iter()
                .map(|(old, new)| ((*old).to_owned(), (*new).to_owned()))
                .collect(),
            removed: owned(removed),
            inserted: owned(inserted),
        }
    }

    #[test]
    fn upg_002_addresses_from_version_to_version() {
        let one = names(
            &[("a", "b"), ("a/x", "y"), ("l/*/s", "t"), ("b", "c")],
            &["gone", "l/*/gone"],
            &["l/*/new", "short"],
        );
        let follows = |address| one.follow(address);
        assert_eq!(follows("a/x/s").as_deref(), Some("b/y/s"));
        assert_eq!(follows("a/z").as_deref(), Some("b/z"));
        assert_eq!(
            follows("b").as_deref(),
            Some("c"),
            "the names change places"
        );
        assert_eq!(follows("l/12/s").as_deref(), Some("l/12/t"));
        assert_eq!(follows("l/m/s").as_deref(), Some("l/m/s"), "no number");
        assert_eq!((follows("gone"), follows("l/3/gone")), (None, None));

        let two = names(&[("l/*/new", "newer"), ("b", "d")], &["short"], &[]);
        let all = [one, two];
        assert_eq!(follow(&all, "a").as_deref(), Ok("d"));
        assert_eq!(follow(&all, "gone"), Err(0));
        assert_eq!(follow(&all, "short"), Err(1));
        assert_eq!(inserted(&all, "l/7/newer"), Some((0, "l/7/new".into())));
        assert_eq!(inserted(&all, "l/7/new"), None);
        assert_eq!(inserted(&all, "short"), None);
        // `a` is `b` now, and another `a` is in its place.
        let instead = [names(&[("a", "b")], &[], &["a"])];
        assert_eq!(inserted(&instead, "a"), Some((0, "a".into())));
        assert_eq!(inserted(&instead, "b"), None);
    }
}
