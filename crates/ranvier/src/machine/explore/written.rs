//! Journals as a version writes them, and whether this one reads them and does next what
//! that one would have done. The files are for `testing/formats.rs`.

use super::super::adopt::Names;
use super::super::record::Deed;
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// One execution.
#[derive(Serialize, Deserialize)]
struct Written {
    /// The definitions it had, with their fingerprints: the version that went on with it is
    /// found by them.
    plans: Vec<(String, Plan)>,
    moves: Vec<Moved>,
}

/// What was written together, or a round that was committed, and what there was to do then.
#[derive(Serialize, Deserialize)]
struct Moved {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    records: Vec<Record>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    round: Option<String>,
    next: Vec<String>,
}

impl Written {
    /// The state after so many moves, read from the journal by the code as it is now.
    fn state(&self, moves: usize) -> (Arc<Plan>, State) {
        let find = |fingerprint: &str| {
            let plan = self.plans.iter().find(|(name, _)| name == fingerprint);
            plan.map(|(_, plan)| Arc::new(plan.clone()))
        };
        let (mut records, mut positions) = (Vec::new(), BTreeMap::new());
        let mut attempts = BTreeMap::new();
        for moved in &self.moves[..moves] {
            for record in &moved.records {
                match record {
                    Record::Began { step, attempt, .. } => {
                        attempts.insert(step.clone(), *attempt);
                    }
                    Record::Succeeded { step, .. } => _ = positions.remove(step),
                    _ => {}
                }
                records.push(record.clone());
            }
            if let Some(round) = &moved.round {
                positions.insert(round.clone(), attempts[round]);
            }
        }
        let folded = State::fold(find, &records, &positions);
        let folded = folded.unwrap_or_else(|why| panic!("{why:?}: {records:?}"));
        (folded.plan, folded.state)
    }

    /// What there is to do after each move.
    fn answers(&self) -> Vec<Vec<String>> {
        let answers = (1..=self.moves.len()).map(|moves| {
            let (plan, state) = self.state(moves);
            let next = next(&plan, &state);
            let next = next.iter().map(|it| words(&plan, &state, it));
            let signals = state.signals.iter();
            let signals = signals.map(|(step, answer)| format!("{step} is told {}", json(answer)));
            next.chain(signals).collect()
        });
        answers.collect()
    }
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

/// An answer without the names that the code has for it.
fn words(plan: &Plan, state: &State, answer: &Answer) -> String {
    let at = |what: &str, at: &At| format!("{what} {}", state.address(plan, at));
    let from = |time: &Option<Time>| time.map_or(String::new(), |time| format!(" {}", time.0));
    match answer {
        Answer::Run { at: it, not_before } => {
            let input = state.lane(plan, &it.path).1.input_of(it.node);
            at("run", it) + &from(not_before) + " with " + &json(input)
        }
        Answer::Undo { at: it, not_before } => at("undo", it) + &from(not_before),
        Answer::Choose { at: it } => at("choose", it),
        Answer::Drop { at: it } => at("drop", it),
        Answer::StopChild { at: it } => at("stop the child of", it),
        Answer::Wait { at: it, until } => at("wait for", it) + &from(until),
        Answer::Busy { at: it } => at("busy with", it),
        Answer::UndoBusy { at: it } => at("busy with the undo of", it),
        Answer::Held { at: it, why } => {
            let why = match why {
                Held::Unknown => "unknown",
                Held::Lost => "lost",
                Held::LostRepeatedly => "lost repeatedly",
                Held::Accident => "accident",
                Held::Refused => "refused",
                Held::Partial => "partial",
            };
            format!("{} {why}", at("ask a person about", it))
        }
        Answer::UndoHeld { at: it } => at("ask a person about the undo of", it),
        Answer::NoLanes { at: it } => at("no list for", it),
        Answer::Paused => "paused".to_owned(),
        Answer::End(end) => format!("end {}", json(end)),
        Answer::Ended => "ended".to_owned(),
    }
}

/// Records that no step waits for. The last two can come after the end, and the last only then.
fn aside(plan: &Plan) -> Vec<(&'static str, Record)> {
    let step = || "n0".to_owned();
    let is_signal = |node: &Node| matches!(node, Node::Step(step) if step.kind == Kind::Signal);
    let signals = plan.nodes.iter().enumerate();
    let signals = signals.filter(|(_, node)| is_signal(node));
    let signals = signals.map(|(index, _)| {
        let signalled = Record::Signalled {
            step: format!("n{index}"),
            value: list(),
            by: Caller::new("bob"),
        };
        ("signalled", signalled)
    });
    let decision = Decision::Happened { value: None };
    let settle = Deed::Settle {
        step: step(),
        undo: false,
        decision,
    };
    let proposed = [settle, Deed::Close].map(|what| {
        let proposed = Record::Proposed {
            what,
            by: somebody(),
            reason: text(),
        };
        ("proposed", proposed)
    });
    let rejected = Record::Rejected {
        by: somebody(),
        reason: text(),
    };
    let late = Record::Late {
        step: step(),
        undo: false,
        attempt: 1,
        answer: "succeeded".to_owned(),
    };
    let restarted = Record::Restarted {
        id: "again".to_owned(),
        by: somebody(),
        approved_by: None,
    };
    let mut all: Vec<_> = signals.collect();
    all.extend(proposed);
    all.extend([("rejected", rejected), ("late", late)]);
    all.push(("again", restarted));
    all
}

/// One that goes on in a version with other names and other values, and is undone there.
fn with_other_names() -> Written {
    let [old, new] = plans::with_other_names();
    let started = Record::Started(Started {
        plan: old.fingerprint(),
        input: list(),
        key: "k".into(),
        sealed_by: None,
        caller: Caller::new("ann"),
        trace: None,
        parent: None,
        restarts: None,
    });
    let mut written = Written {
        plans: vec![(old.fingerprint(), old), (new.fingerprint(), new.clone())],
        moves: Vec::new(),
    };
    let mut add = |record: Option<Record>, answered: Option<Answered>| {
        let record = record.unwrap_or_else(|| {
            let (plan, state) = written.state(written.moves.len());
            match (&next(&plan, &state)[..], answered) {
                ([Answer::Run { at, .. }], None) => state.begin(&plan, at, ("", ""), NOW),
                ([Answer::Undo { at, .. }], None) => state.begin_undo(&plan, at, ""),
                ([Answer::Busy { at } | Answer::Wait { at, .. }], Some(answered)) => {
                    let mut records = state.answer(&plan, at, answered, NOW);
                    records.pop().unwrap()
                }
                (next, _) => panic!("{next:?}"),
            }
        });
        written.moves.push(Moved {
            records: vec![record],
            round: None,
            next: Vec::new(),
        });
    };
    let number = |number: u32| Json::of(&number).unwrap();
    add(Some(started), None);
    for output in [1, 2] {
        add(None, None);
        add(None, Some(Answered::Ok(number(output))));
    }
    add(None, None);
    let signalled = Record::Signalled {
        step: "n2".into(),
        value: number(3),
        by: Caller::new("bob"),
    };
    add(Some(signalled), None);
    let names = Names {
        renamed: [("n0".to_owned(), "first".to_owned())].into(),
        removed: vec!["n1".into()],
        inserted: vec!["new".into()],
    };
    let with = Adoption {
        names: vec![names],
        input: Some(number(4)),
        values: [("first", 5), ("new", 6)]
            .map(|(step, value)| (step.to_owned(), number(value)))
            .into(),
    };
    let plan = new.fingerprint();
    add(Some(Record::Adopted { plan, with }), None);
    add(None, Some(Answered::Ok(number(7))));
    add(None, None);
    add(None, Some(Answered::Refused(text())));
    add(None, None);
    let answers = written.answers();
    for (moved, next) in written.moves.iter_mut().zip(answers) {
        moved.next = next;
    }
    written
}

/// One way through a definition, in which everything that `luck` decides is the same each time.
fn walk(plan: &Plan, later: Option<&Plan>, mut luck: u64) -> (Written, Vec<String>) {
    let mut pick = move |count: usize| {
        luck = luck.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(luck >> 33).unwrap() % count
    };
    let started = Record::Started(Started {
        plan: plan.fingerprint(),
        input: list(),
        key: "k".into(),
        sealed_by: None,
        caller: Caller::new("ann"),
        trace: None,
        parent: None,
        restarts: None,
    });
    let moved = |records, round| Moved {
        records,
        round,
        next: Vec::new(),
    };
    let (mut now, mut stand) = (plan, start(plan));
    let mut attempts = BTreeMap::<String, u32>::new();
    let mut written = Written {
        plans: vec![(plan.fingerprint(), plan.clone())],
        moves: vec![moved(vec![started], None)],
    };
    let mut met = Vec::new();
    while written.moves.len() < 40 {
        if let Some(later) = later
            && written.plans.len() == 1
            && pick(4) == 0
            && stand.state.ended.is_none()
            && let Ok(state) = adopt(
                plan,
                later,
                // Without the names, which a stand does not have, it would take over too much.
                &written.state(written.moves.len()).1,
                &[],
                &mut super::Written(&Adoption::default()),
            )
        {
            written.plans.push((later.fingerprint(), later.clone()));
            let adopted = Record::Adopted {
                plan: later.fingerprint(),
                with: Adoption::default(),
            };
            written.moves.push(moved(vec![adopted], None));
            met.push("adopted".to_owned());
            (now, stand.state) = (later, state.bare());
            continue;
        }
        // What changes nothing for the steps, or only later.
        let aside = aside(now);
        if stand.state.ended.is_none() && pick(6) == 0 {
            let (label, record) = aside[pick(aside.len() - 1)].clone();
            met.push(label.to_owned());
            written.moves.push(moved(vec![record], None));
            continue;
        }
        // Whoever closes it or stops it would end most of them soon, and a pause is no step.
        let mut ways = moves(now, &stand);
        if pick(8) > 0 {
            let rare = ["close", "cancel", "consumer lost", "pause"];
            ways.retain(|way| !rare.contains(&way.label));
        }
        if ways.is_empty() {
            if stand.state.ended.is_some() {
                let [.., late, again] = &aside[..] else {
                    unreachable!()
                };
                for (_, record) in [late, again] {
                    written.moves.push(moved(vec![record.clone()], None));
                }
                break;
            }
            continue;
        }
        let mut way = ways.swap_remove(pick(ways.len()));
        let kind = way.at.as_ref().map(|at| {
            let (inner, _) = stand.state.lane(now, &at.path);
            match &inner.nodes[at.node] {
                Node::Step(step) => format!("{:?} {:?}", step.kind, step.undo),
                _ => String::new(),
            }
        });
        let depth = way.at.as_ref().map_or(0, |at| at.path.len());
        met.push(format!("{} {kind:?} {depth}", way.label));
        stand = follow(now, &stand, &way);
        for record in &mut way.records {
            if let Record::Began { step, attempt, .. } = record {
                let count = attempts.entry(step.clone()).or_default();
                *count += 1;
                *attempt = *count;
            }
        }
        written.moves.push(moved(way.records, way.round));
    }
    let answers = written.answers();
    for (moved, next) in written.moves.iter_mut().zip(answers) {
        moved.next = next;
    }
    (written, met)
}

/// Few executions in which everything happens that can: one is taken if something happens
/// in it that did not in those before.
pub(crate) fn write() -> String {
    let mut seen = HashSet::new();
    let mut lines = json(&with_other_names()) + "\n";
    for (index, (plan, with)) in plans::all().iter().enumerate() {
        let later = match with {
            With::Later(later) => Some(later),
            With::Nothing | With::Child(_) => None,
        };
        for luck in 0..16 {
            let (written, met) = walk(plan, later, (index * 16 + luck) as u64);
            let words = |next: &Vec<String>| {
                let kinds = next.iter().map(|it| it.split(" n").next().unwrap_or(it));
                kinds.collect::<Vec<_>>().join(", ")
            };
            let next = written.moves.iter().map(|moved| words(&moved.next));
            // All of them in one pass: none of `next` may be left out.
            let new = met.into_iter().chain(next);
            if new.filter(|it| seen.insert(it.clone())).count() > 0 {
                lines += &json(&written);
                lines.push('\n');
            }
        }
    }
    lines
}

/// Whether what was written is read as it was meant. How many moves were in it.
pub(crate) fn read(text: &str, file: &str) -> usize {
    let mut read = 0;
    for (number, line) in text.lines().enumerate() {
        let place = format!("{file}:{}", number + 1);
        let written: Written = serde_json::from_str(line).expect(&place);
        for (fingerprint, plan) in &written.plans {
            assert_eq!(plan.fingerprint(), *fingerprint, "{place}");
        }
        let before: Vec<_> = written.moves.iter().map(|moved| &moved.next).collect();
        let now = written.answers();
        assert_eq!(now.iter().collect::<Vec<_>>(), before, "{place}");
        read += written.moves.len();
    }
    read
}
