//! Whether an execution can go on with another definition. What has happened is
//! fixed; what has not begun may be anything.

use super::plan::{Node, Plan, Step};
use super::state::{Done, Lane, State, Sub, UndoState};

/// The execution in the new definition, or the address of what stands in the
/// way. The journal itself is never changed: whoever reads it comes by here
/// again.
pub(crate) fn adopt(old: &Plan, new: &Plan, state: &State) -> Result<State, String> {
    let mut state = state.clone();
    state.root = lane(old, new, &state.root).map_err(|mut names| {
        names.reverse();
        names.join("/")
    })?;
    state.root.advance_all(new);
    Ok(state)
}

/// The names on the way to what does not fit, the innermost first.
type Misfit = Vec<String>;

fn lane(old: &Plan, new: &Plan, lane: &Lane) -> Result<Lane, Misfit> {
    let mut adopted = lane.clone();
    for (node, done) in lane.done.iter().enumerate() {
        let old = &old.nodes[node];
        let new = new
            .nodes
            .get(node)
            .ok_or_else(|| vec![old.name().to_owned()])?;
        adopted.done[node] = passed(old, new, done)?;
    }
    let Some(node) = old.nodes.get(lane.at) else {
        return Ok(adopted);
    };
    let misfit = || vec![node.name().to_owned()];
    if let Some(sub) = &lane.sub {
        let has_begun =
            |(plan, lane, _): (&Plan, &Lane, bool)| *lane != Lane::new(plan, lane.input.clone());
        if sub.arm.is_none() && !sub.parts(node).any(has_begun) {
            adopted.sub = None;
            return Ok(adopted);
        }
        let new = new.nodes.get(lane.at).ok_or_else(misfit)?;
        adopted.sub = Some(lanes(node, new, sub)?);
        return Ok(adopted);
    }
    let now = &lane.now;
    if now.refused || now.kind.is_none() && !now.instead {
        return Ok(adopted);
    }
    let (Node::Step(old), Some(Node::Step(new))) = (node, new.nodes.get(lane.at)) else {
        return Err(misfit());
    };
    let in_the_middle = now.open || now.unsure || now.moved;
    let same_kind = now.kind == Some(new.kind(now.instead));
    if same_names(old, new, now.instead) && (!in_the_middle || same_kind) {
        Ok(adopted)
    } else {
        Err(misfit())
    }
}

fn same_names(old: &Step, new: &Step, instead: bool) -> bool {
    let name = |step: &Step| step.instead.as_ref().map(|instead| instead.name.clone());
    old.name == new.name && (!instead || name(old) == name(new))
}

fn passed(old: &Node, new: &Node, done: &Done) -> Result<Done, Misfit> {
    let misfit = || vec![old.name().to_owned()];
    match (old, new, done) {
        (Node::Step(old), Node::Step(new), Done::Step { undo, instead, .. }) => {
            let in_the_middle = undo.kind.is_some() && undo.state == UndoState::Due;
            let fits = same_names(old, new, *instead)
                && old.undo.is_some() == new.undo.is_some()
                && (!in_the_middle || undo.kind == new.undo);
            if fits {
                Ok(done.clone())
            } else {
                Err(misfit())
            }
        }
        (_, _, Done::Lanes { output, sub }) => {
            let sub = lanes(old, new, sub)?;
            Ok(Done::Lanes {
                output: output.clone(),
                sub,
            })
        }
        _ => Err(misfit()),
    }
}

fn lanes(old: &Node, new: &Node, sub: &Sub) -> Result<Sub, Misfit> {
    let misfit = || vec![old.name().to_owned()];
    let mut arm = None;
    let same = old.name() == new.name()
        && match (old, new) {
            (Node::All(old), Node::All(new)) => {
                let same = |(old, new): (&super::plan::LanePlan, &super::plan::LanePlan)| {
                    old.plan.name == new.plan.name && old.optional == new.optional
                };
                old.lanes.len() == new.lanes.len() && old.lanes.iter().zip(&new.lanes).all(same)
            }
            (Node::Each(old), Node::Each(new)) => old.lane.optional == new.lane.optional,
            (Node::Choose(old), Node::Choose(new)) => {
                let chosen = &old.arms[sub.arm.unwrap_or(0)].name;
                arm = new.arms.iter().position(|arm| arm.name == *chosen);
                arm.is_some()
            }
            _ => false,
        };
    if !same {
        return Err(misfit());
    }
    let mut adopted = Sub {
        arm,
        lanes: sub.lanes.clone(),
    };
    for (index, (plan, inner, _)) in sub.parts(old).enumerate() {
        let later = adopted.plan(new, index).0;
        let outwards = |mut names: Misfit| {
            names.extend([plan.name.clone(), old.name().to_owned()]);
            names
        };
        adopted.lanes[index] = lane(plan, later, inner).map_err(outwards)?;
        // What a finished lane has handed on is used already.
        if inner.is_through(plan) && plan.nodes.len() != later.nodes.len() {
            return Err(misfit());
        }
    }
    Ok(adopted)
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
