//! The definitions that are explored, and pairs of them for an execution that
//! goes on in another one.

use super::super::plan::{
    All, Choose, Each, Instead, Kind, LanePlan, Node, Plan, Policy, Retry, Step, UndoKind,
};
use Kind::{Child, Once, Repeatable, Rounds, Signal, Stream, Tx};

/// What is explored together with a definition.
pub(super) enum With {
    Nothing,
    /// The definition may be replaced by this one at any moment.
    Later(Plan),
    /// Its child step waits for an execution of this one.
    Child(Plan),
}

fn step(kind: Kind) -> Step {
    Step {
        name: String::new(),
        kind,
        undo: None,
        instead: None,
        hold_on_refusal: false,
        guarded: false,
        child: None,
        policy: Policy::default(),
    }
}

impl Step {
    fn undo(self, undo: impl Into<Option<UndoKind>>) -> Self {
        Self {
            undo: undo.into(),
            ..self
        }
    }
    fn tries(mut self, count: u32) -> Self {
        self.policy.retry = Retry::attempts(count);
        self
    }
    /// The model counts the attempts of both together.
    fn or(self, kind: impl Into<Option<Kind>>) -> Self {
        let policy = self.policy;
        let instead = kind.into().map(|kind| Instead {
            name: String::new(),
            kind,
            policy,
        });
        Self { instead, ..self }
    }
    fn hold(self) -> Self {
        Self {
            hold_on_refusal: true,
            ..self
        }
    }
    fn node(self) -> Node {
        Node::Step(self)
    }
}

/// Names come from the places, so that two definitions differ in shape only.
fn plan(name: &str, nodes: &[Node]) -> Plan {
    let named = |(index, node): (usize, &Node)| {
        let mut node = node.clone();
        let name = format!("n{index}");
        match &mut node {
            Node::Step(step) => {
                if let Some(instead) = &mut step.instead {
                    instead.name = format!("{name}x");
                }
                step.name = name;
            }
            Node::All(all) => all.name = name,
            Node::Each(each) => each.name = name,
            Node::Choose(choose) => choose.name = name,
        }
        node
    };
    Plan {
        name: name.into(),
        version: None,
        nodes: nodes.iter().enumerate().map(named).collect(),
    }
}

fn fork(lanes: &[(&[Node], bool)]) -> Node {
    let lane = |(index, (nodes, optional)): (usize, &(&[Node], bool))| LanePlan {
        plan: plan(&format!("l{index}"), nodes),
        optional: *optional,
    };
    Node::All(All {
        name: String::new(),
        lanes: lanes.iter().enumerate().map(lane).collect(),
    })
}

fn each(nodes: &[Node], optional: bool) -> Node {
    let lane = LanePlan {
        plan: plan("l", nodes),
        optional,
    };
    Node::Each(Each {
        name: String::new(),
        lane,
    })
}

fn pick(arms: &[&[Node]]) -> Node {
    let arm = |(index, nodes): (usize, &&[Node])| plan(&format!("a{index}"), nodes);
    Node::Choose(Choose {
        name: String::new(),
        arms: arms.iter().enumerate().map(arm).collect(),
    })
}

/// Two versions, of which the second has another name for the first step, one more, and one
/// less.
pub(super) fn with_other_names() -> [Plan; 2] {
    let undone = || step(Once).undo(UndoKind::Once).node();
    let signal = || step(Signal).node();
    let old = plan("w", &[undone(), step(Once).node(), signal()]);
    let mut new = plan("w", &[undone(), undone(), signal(), step(Once).node()]);
    for (node, name) in new.nodes.iter_mut().zip(["first", "new", "n2", "last"]) {
        if let Node::Step(step) = node {
            step.name = name.to_owned();
        }
    }
    [old, new]
}

const UNDO: [Option<UndoKind>; 3] = [None, Some(UndoKind::Once), Some(UndoKind::Repeatable)];

pub(super) fn all() -> Vec<(Plan, With)> {
    let mut found = Vec::new();
    let mut add = |nodes: &[Node]| found.push((plan("w", nodes), With::Nothing));

    let mut first = Vec::new();
    for kind in [Once, Repeatable, Tx] {
        for undo in UNDO {
            for tries in [1, 2] {
                for instead in [None, Some(Once), Some(Repeatable)] {
                    first.push(step(kind).undo(undo).tries(tries).or(instead).node());
                }
            }
        }
    }
    first.extend([1, 2].map(|tries| step(Rounds).tries(tries).node()));
    first.extend([
        step(Signal).node(),
        step(Child).node(),
        step(Child).undo(UndoKind::Once).node(),
        step(Once).undo(UndoKind::Once).hold().node(),
        step(Repeatable).tries(2).hold().node(),
        step(Rounds).hold().node(),
    ]);
    let mut last = Vec::new();
    for kind in [Once, Repeatable, Tx, Rounds] {
        last.extend([1, 2].map(|tries| step(kind).tries(tries).node()));
    }
    last.extend([
        step(Once)
            .undo(UndoKind::Once)
            .tries(2)
            .or(Repeatable)
            .node(),
        step(Stream).node(),
        step(Signal).node(),
        step(Child).node(),
        step(Tx).hold().node(),
    ]);
    let made = step(Once).undo(UndoKind::Once).node();
    let middle = [
        made.clone(),
        step(Repeatable).undo(UndoKind::Repeatable).tries(2).node(),
        step(Rounds).node(),
    ];
    for a in &first {
        for b in &last {
            add(&[a.clone(), b.clone()]);
        }
    }
    for a in first.iter().step_by(5) {
        for m in &middle {
            for b in &last {
                add(&[a.clone(), m.clone(), b.clone()]);
            }
        }
    }

    // Lanes: every pair of shapes, with none, one and both of them optional,
    // with and without a step before and after.
    let tx = step(Tx).node();
    let rounds = step(Rounds).node();
    let wait = step(Signal).node();
    let once = step(Once).node();
    let lanes: Vec<Vec<Node>> = vec![
        vec![made.clone()],
        vec![step(Repeatable).undo(UndoKind::Repeatable).node()],
        vec![tx.clone()],
        vec![rounds.clone()],
        vec![wait.clone()],
        vec![step(Child).undo(UndoKind::Once).node()],
        vec![step(Tx).hold().node()],
        vec![made.clone(), tx.clone()],
    ];
    let mut pairs = Vec::new();
    for (index, a) in lanes.iter().enumerate() {
        pairs.extend(lanes[index..].iter().map(|b| (a, b)));
    }
    for (a, b) in &pairs {
        for (x, y) in [(false, false), (true, false), (true, true)] {
            add(&[fork(&[(a, x), (b, y)])]);
        }
    }
    for (a, b) in pairs.iter().step_by(3) {
        add(&[made.clone(), fork(&[(a, false), (b, false)])]);
        add(&[made.clone(), fork(&[(a, false), (b, true)])]);
        add(&[fork(&[(a, true), (b, false)]), tx.clone()]);
    }

    // Choices, lanes in lanes, lanes before a stream, three lanes.
    let chosen = pick(&[
        std::slice::from_ref(&made),
        std::slice::from_ref(&rounds),
        &[],
    ]);
    for b in [once.clone(), step(Tx).tries(2).node(), step(Stream).node()] {
        add(&[made.clone(), chosen.clone(), b]);
    }
    for lane in &lanes {
        add(&[pick(&[lane, &[]]), once.clone()]);
    }
    let one = |node: &Node| [node.clone()];
    let small = fork(&[(&one(&made), false), (&one(&tx), false)]);
    let half = fork(&[(&one(&made), true), (&one(&tx), false)]);
    let both = [made.clone(), tx.clone()];
    add(&[fork(&[
        (&[made.clone(), small.clone()], true),
        (&one(&tx), false),
    ])]);
    add(&[fork(&[(&one(&half), false), (&one(&made), false)])]);
    add(&[fork(&[(&one(&chosen), true), (&one(&made), false)])]);
    add(&[
        fork(&[(&one(&made), false), (&one(&rounds), false)]),
        step(Stream).node(),
    ]);
    add(&[
        fork(&[(&one(&made), true), (&one(&made), false)]),
        step(Stream).node(),
    ]);
    // A stream, and what comes after it without the consumer.
    let stream = step(Stream).node();
    for after in [&once, &tx, &rounds, &wait, &chosen, &small] {
        add(&[made.clone(), stream.clone(), after.clone()]);
        add(&[stream.clone(), made.clone(), after.clone()]);
    }
    add(&[
        made.clone(),
        stream.clone(),
        step(Child).undo(UndoKind::Once).node(),
        tx.clone(),
    ]);
    let undone = step(Tx).undo(UndoKind::Repeatable).node();
    add(&[fork(&[
        (&one(&undone), false),
        (&one(&tx), true),
        (&one(&wait), false),
    ])]);

    // The definition changes on the way.
    let mut change =
        |old: &[Node], new: &[Node]| found.push((plan("w", old), With::Later(plan("w", new))));
    let changing = [
        once.clone(),
        step(Repeatable).node(),
        tx.clone(),
        step(Once).tries(2).node(),
        step(Once).or(Repeatable).node(),
        step(Repeatable).tries(2).or(Once).node(),
        rounds.clone(),
        wait.clone(),
        step(Child).node(),
        step(Tx).hold().node(),
    ];
    for a in [&made, &middle[1]] {
        for old in &changing {
            for new in &changing {
                change(&[a.clone(), old.clone()], &[a.clone(), new.clone()]);
                change(
                    &[a.clone(), old.clone()],
                    &[a.clone(), new.clone(), once.clone()],
                );
            }
        }
    }
    for old in [UNDO[1], UNDO[2]] {
        for new in [UNDO[1], UNDO[2], None] {
            let of = |undo| step(Once).undo(undo).node();
            change(&[of(old), once.clone()], &[of(new), once.clone()]);
            let of = |undo| [fork(&[(&[of(undo)], true), (&one(&tx), false)])];
            change(&of(old), &of(new));
        }
    }
    let mut add = |nodes: &[Node]| found.push((plan("w", nodes), With::Nothing));
    for kind in [Once, Repeatable, Child] {
        for instead in [Once, Repeatable] {
            add(&[
                step(kind).undo(UndoKind::Once).or(instead).hold().node(),
                tx.clone(),
            ]);
        }
    }
    let forks = [
        tx.clone(),
        small.clone(),
        half,
        fork(&[(&one(&made), false), (&[step(Repeatable).node()], false)]),
        fork(&[(&both, false), (&one(&tx), false)]),
        chosen.clone(),
        pick(&[std::slice::from_ref(&made)]),
    ];
    for old in &forks {
        for new in forks.iter().filter(|new| *new != old) {
            let mut change = |old: &[Node], new: &[Node]| {
                found.push((plan("w", old), With::Later(plan("w", new))))
            };
            change(&one(old), &one(new));
            change(&[old.clone(), tx.clone()], &[new.clone(), once.clone()]);
        }
    }

    // The lanes of a list; every list here has two items.
    for lane in &lanes {
        for optional in [false, true] {
            let lanes = each(lane, optional);
            found.push((plan("w", std::slice::from_ref(&lanes)), With::Nothing));
            found.push((
                plan("w", &[made.clone(), lanes.clone(), tx.clone()]),
                With::Nothing,
            ));
            for later in [
                each(&[lane.as_slice(), &one(&tx)].concat(), optional),
                each(lane, !optional),
                chosen.clone(),
            ] {
                found.push((
                    plan("w", std::slice::from_ref(&lanes)),
                    With::Later(plan("w", &[later])),
                ));
            }
        }
    }
    let inner = fork(&[(&[each(&one(&made), true)], false), (&one(&tx), true)]);
    found.push((plan("w", &[inner, once.clone()]), With::Nothing));

    // A parent and its child. A parent with lanes and a child with lanes are
    // half of all states and no new shape.
    let child = step(Child).node();
    let parents: [Vec<Node>; 6] = [
        vec![child.clone()],
        vec![made.clone(), step(Child).undo(UndoKind::Once).node()],
        vec![step(Child).undo(UndoKind::Once).or(Once).node(), tx.clone()],
        vec![step(Child).hold().node()],
        vec![fork(&[
            (&[step(Child).undo(UndoKind::Once).node()], false),
            (&one(&tx), false),
        ])],
        vec![fork(&[(&one(&child), true), (&one(&once), false)])],
    ];
    let children: [Vec<Node>; 5] = [
        vec![once.clone()],
        both.to_vec(),
        vec![rounds],
        vec![wait, step(Repeatable).undo(UndoKind::Repeatable).node()],
        vec![small],
    ];
    for parent in &parents {
        for child in &children {
            if matches!(
                (&parent[0], &child[0]),
                (Node::Step(_), _) | (_, Node::Step(_))
            ) {
                found.push((plan("w", parent), With::Child(plan("c", child))));
            }
        }
    }
    found
}
