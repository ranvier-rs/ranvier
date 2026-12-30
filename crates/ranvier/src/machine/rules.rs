//! The rules of `docs/spec`, one after another.

use super::adopt::{Adoption, Names, PART, Written, adopt};
use super::decide::{Answered, Said};
use super::next::{Answer, next};
use super::plan::{
    All, Choose, Each, Instead, Kind, LanePlan, Node, Plan, Policy, Retry, Step, UndoKind,
};
use super::record::{Cause, Decision, End, Record, Request, Started, Then, Time};
use super::state::{At, State};
use super::view::{closed, may_close};
use crate::caller::{Actor, Caller};
use crate::json::Json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

fn step(name: &str, kind: Kind) -> Step {
    Step {
        name: name.into(),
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
    fn undone(self, undo: UndoKind) -> Self {
        Self {
            undo: Some(undo),
            ..self
        }
    }
    fn tried(mut self, count: u32) -> Self {
        self.policy.retry = Retry::attempts(count).every(Duration::from_millis(7));
        self
    }
    fn or_else(self, name: &str, tries: u32) -> Self {
        let policy = Policy {
            retry: Retry::attempts(tries),
            ..Policy::default()
        };
        let instead = Instead {
            name: name.into(),
            kind: Kind::Once,
            policy,
        };
        Self {
            instead: Some(instead),
            ..self
        }
    }
}

impl From<Step> for Node {
    fn from(step: Step) -> Self {
        Self::Step(step)
    }
}

fn once(name: &str) -> Step {
    step(name, Kind::Once)
}

/// A step that must be undone.
fn made(name: &str) -> Step {
    once(name).undone(UndoKind::Once)
}

fn plan(name: &str, nodes: impl IntoIterator<Item = Node>) -> Plan {
    Plan {
        name: name.into(),
        version: None,
        nodes: nodes.into_iter().collect(),
    }
}

fn all(name: &str, lanes: impl IntoIterator<Item = (Plan, bool)>) -> Node {
    let lanes = lanes
        .into_iter()
        .map(|(plan, optional)| LanePlan { plan, optional })
        .collect();
    Node::All(All {
        name: name.into(),
        lanes,
    })
}

/// An execution, driven by hand.
#[derive(Clone)]
struct Run {
    plan: Plan,
    state: State,
    records: Vec<Record>,
}

fn json(text: &str) -> Json {
    serde_json::from_str(text).unwrap()
}

fn no() -> Answered {
    Answered::Refused("no".into())
}

fn later() -> Answered {
    Answered::Temporary("later".into())
}

fn unknown() -> Answered {
    Answered::Unknown("?".into())
}

fn accident() -> Answered {
    Answered::Accident(Cause::Fault, "panic".into())
}

fn ok() -> Answered {
    Answered::Ok(Json::null())
}

fn kim() -> Actor {
    Caller::new("kim").actor()
}

const NOW: Time = Time(100);

impl Run {
    fn new(nodes: impl IntoIterator<Item = Node>) -> Self {
        Self::with_input(nodes, "null")
    }

    fn with_input(nodes: impl IntoIterator<Item = Node>, input: &str) -> Self {
        let plan = plan("w", nodes);
        let state = State::new(&plan, json(input));
        let started = Record::Started(Started {
            plan: plan.fingerprint(),
            input: json(input),
            key: "k".into(),
            sealed_by: None,
            caller: Caller::new("kim"),
            trace: None,
            parent: None,
            restarts: None,
        });
        Self {
            plan,
            state,
            records: vec![started],
        }
    }

    fn write(&mut self, records: impl IntoIterator<Item = Record>) {
        for record in records {
            self.state.apply(&self.plan, &record).unwrap();
            self.records.push(record);
        }
    }

    /// What there is to do, in words.
    fn next(&self) -> String {
        let address = |at: &At| self.state.address(&self.plan, at);
        let word = |answer: &Answer| match answer {
            Answer::Run {
                at,
                not_before: None,
            } => format!("run {}", address(at)),
            Answer::Run {
                at,
                not_before: Some(time),
            } => format!("run {} at {}", address(at), time.0),
            Answer::Undo { at, .. } => format!("undo {}", address(at)),
            Answer::Choose { at } => format!("choose {}", address(at)),
            Answer::Drop { at } => format!("drop {}", address(at)),
            Answer::StopChild { at } => format!("stop child {}", address(at)),
            Answer::Wait { at, .. } => format!("wait {}", address(at)),
            Answer::Busy { at } => format!("busy {}", address(at)),
            Answer::UndoBusy { at } => format!("undo busy {}", address(at)),
            Answer::Held { at, why } => format!("held {} {why:?}", address(at)),
            Answer::UndoHeld { at } => format!("undo held {}", address(at)),
            Answer::NoLanes { at } => format!("no lanes {}", address(at)),
            Answer::Paused => "paused".into(),
            Answer::End(End::Completed { value }) => format!("completed {}", value.text()),
            Answer::End(End::Failed(failed)) => {
                format!("failed {}: {}", failed.step, failed.reason)
            }
            Answer::End(End::Cancelled { by }) => format!("cancelled by {}", by.subject),
            Answer::End(End::Closed { .. }) | Answer::Ended => "ended".into(),
        };
        next(&self.plan, &self.state)
            .iter()
            .map(word)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn at(&self, step: &str) -> At {
        self.state.at(&self.plan, step).unwrap()
    }

    fn begin(&mut self, step: &str) -> &mut Self {
        let record = self
            .state
            .begin(&self.plan, &self.at(step), ("e", "k"), NOW);
        self.write([record]);
        self
    }

    fn answer(&mut self, step: &str, answered: Answered) -> &mut Self {
        let records = self.state.answer(&self.plan, &self.at(step), answered, NOW);
        self.write(records);
        self
    }

    fn step(&mut self, step: &str, answered: Answered) -> &mut Self {
        self.begin(step).answer(step, answered)
    }

    fn begin_undo(&mut self, step: &str) -> &mut Self {
        let record = self.state.begin_undo(&self.plan, &self.at(step), "k");
        self.write([record]);
        self
    }

    fn undo(&mut self, step: &str, answered: Answered) -> &mut Self {
        self.begin_undo(step);
        let record = self
            .state
            .answer_undo(&self.plan, &self.at(step), answered, NOW);
        self.write([record]);
        self
    }

    fn lose(&mut self, step: &str) -> &mut Self {
        let at = self.at(step);
        let records = self.state.lose(&self.plan, &at, "r1", NOW);
        let Record::Lost { then, .. } = records[0].clone() else {
            panic!("{records:?}")
        };
        self.write(records);
        let held = self.state.lane(&self.plan, &at.path).1.now.held;
        assert_eq!(then == Then::Hold, held.is_some(), "{then:?}, {held:?}");
        self
    }

    fn lose_undo(&mut self, step: &str) -> &mut Self {
        let record = self.state.lose_undo(&self.plan, &self.at(step), "r1", NOW);
        let Record::UndoLost { then, .. } = record.clone() else {
            panic!("{record:?}")
        };
        self.write([record]);
        assert_eq!(then == Then::Hold, self.next().contains("undo held"));
        self
    }

    fn late(&mut self, step: &str, undo: bool, attempt: u32, answered: Answered) -> &mut Self {
        let records = self
            .state
            .late(Some(&self.plan), step, undo, attempt, answered, NOW);
        self.write(records);
        self
    }

    fn request(&mut self, what: Request) -> &mut Self {
        self.write([Record::Requested { what, by: kim() }]);
        self
    }

    fn settle(&mut self, step: &str, said: Said) -> &mut Self {
        let (undo, decision) = self.state.settle(&self.plan, step, said).unwrap();
        self.write([Record::Settled {
            step: step.into(),
            undo,
            decision,
            by: kim(),
            reason: "seen".into(),
            approved_by: None,
        }]);
        self
    }

    fn key_of(&self, step: &str) -> Option<String> {
        let at = self.at(step);
        self.state.lane(&self.plan, &at.path).1.now.key.clone()
    }

    fn refuses(&self, step: &str, said: Said) -> bool {
        self.state.settle(&self.plan, step, said).is_err()
    }

    /// What the row of the execution says.
    fn row(&self) -> String {
        let view = self.state.view(&self.plan);
        let words = [
            Some(format!("{:?}", view.phase)),
            view.step,
            view.reason.map(|reason| format!("({reason})")),
            view.stands.then(|| "stands".into()),
        ];
        words.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }

    fn last(&self) -> &Record {
        self.records.last().unwrap()
    }

    fn adopt(&self, nodes: impl IntoIterator<Item = Node>) -> Result<String, String> {
        let plan = plan("w", nodes);
        let nothing = Adoption::default();
        let state = adopt(&self.plan, &plan, &self.state, &[], &mut Written(&nothing));
        let state = state.map_err(|misfit| misfit.step)?;
        Ok(Self {
            plan,
            state,
            records: Vec::new(),
        }
        .next())
    }
}

#[test]
fn jrn_004_records_are_read_with_their_own_definition() {
    let mut run = Run::new([made("reserve").into(), once("charge").into()]);
    run.step("reserve", Answered::Ok(json("7")))
        .step("charge", no());
    // `charge` is gone from the new definition; the refusal is still read.
    let new = plan("w", [made("reserve").into(), once("pay").into()]);
    run.records.push(Record::Adopted {
        plan: new.fingerprint(),
        with: Adoption::default(),
    });
    let plans = [run.plan.clone(), new.clone()].map(Arc::new);
    let find = |name: &str| {
        plans
            .iter()
            .find(|plan| plan.fingerprint() == name)
            .cloned()
    };
    let folded = State::fold(find, &run.records, &BTreeMap::new()).unwrap();
    assert_eq!(*folded.plan, new);
    run.plan = new;
    run.state = folded.state;
    assert_eq!(run.next(), "undo reserve");
    run.undo("reserve", ok());
    assert_eq!(run.next(), "failed charge: no");
}

#[test]
fn jrn_005_a_journal_that_does_not_fit_is_refused() {
    let lanes = || {
        all(
            "both",
            [
                (plan("a", [once("x").into()]), false),
                (plan("b", [once("y").into()]), false),
            ],
        )
    };
    let mut run = Run::new([once("reserve").into(), lanes()]);
    let refused = |run: &Run, record: Record| {
        let unfit = run.state.clone().apply(&run.plan, &record).unwrap_err();
        format!("{}: {}", unfit.step, unfit.why)
    };
    let succeeded = |step: &str| Record::Succeeded {
        step: step.into(),
        value: Json::null(),
    };
    let chose = |step: &str| Record::Chose {
        step: step.into(),
        arm: "a".into(),
    };
    let undone = |step: &str| Record::UndoSucceeded { step: step.into() };
    assert_eq!(
        refused(&run, succeeded("reserve")),
        "reserve: no attempt has begun"
    );
    assert_eq!(
        refused(&run, succeeded("other")),
        "other: not the step it is at"
    );
    assert_eq!(
        refused(&run, succeeded("both/a/x")),
        "both/a/x: no such step"
    );
    assert_eq!(
        refused(&run, chose("reserve")),
        "reserve: nothing to choose here"
    );
    assert_eq!(
        refused(&run, undone("reserve")),
        "reserve: the step to undo is not done"
    );
    run.begin("reserve");
    let again = run.last().clone();
    assert_eq!(refused(&run, again), "reserve: began twice");
    let decision = Decision::RunAgain { finish: false };
    let settled = Record::Settled {
        step: "reserve".into(),
        undo: false,
        decision,
        by: kim(),
        reason: String::new(),
        approved_by: None,
    };
    assert_eq!(
        refused(&run, settled),
        "reserve: settled in the middle of an attempt"
    );
    run.answer("reserve", ok()).begin("both/a/x");
    assert_eq!(
        refused(&run, succeeded("both/c/x")),
        "both/c/x: no such step"
    );
    assert_eq!(
        refused(&run, succeeded("both/a")),
        "both/a: not the step it is at"
    );
    assert_eq!(refused(&run, run.records[0].clone()), ": started twice");
    let then = Then::Undo {
        lane: Some("both/z".into()),
        cause: Cause::Refused,
    };
    let nowhere = Record::Refused {
        step: "both/a/x".into(),
        reason: String::new(),
        then,
    };
    assert_eq!(refused(&run, nowhere), "both/a/x: no such lane");
    run.write([Record::Ended(closed(kim()))]);
    assert_eq!(
        refused(&run, succeeded("both/a/x")),
        ": the execution has ended"
    );
    let none = |_: &str| None;
    assert!(State::fold(none, &run.records, &BTreeMap::new()).is_err());
    assert!(State::fold(none, &run.records[1..], &BTreeMap::new()).is_err());
}

#[test]
fn jrn_006_the_row_of_an_execution() {
    let mut run = Run::new([made("a").tried(2).into(), once("b").into()]);
    assert_eq!(run.row(), "Ready a");
    run.begin("a");
    assert_eq!(run.row(), "Running a");
    run.answer("a", later());
    assert_eq!(run.row(), "Waiting a");
    run.request(Request::Pause);
    assert_eq!(run.row(), "Paused stands");
    run.request(Request::Resume).step("a", ok()).begin("b");
    let mut lost = run.clone();
    lost.lose("b");
    assert_eq!(lost.row(), "Held b (the runner was lost) stands");
    run.answer("b", no()).undo("a", no());
    assert_eq!(run.row(), "Held a (no) stands");

    // A lane that waits for a person does not stop the other one.
    let lane = |name| (plan(name, [once("s").into()]), false);
    let mut run = Run::new([all("l", [lane("x"), lane("y")])]);
    run.step("l/x/s", unknown());
    assert_eq!(run.row(), "Held l/x/s (?)");
    run.begin("l/y/s");
    assert_eq!(run.row(), "Held l/x/s (?)");

    let mut run = Run::new([step("a", Kind::Tx).into()]);
    for _ in 0..3 {
        run.begin("a").lose("a");
    }
    let lost = "Held a (it was lost three times) stands";
    assert_eq!(run.row(), lost);
    let lane = LanePlan {
        plan: plan("pack", [once("a").into()]),
        optional: false,
    };
    let name = "p".into();
    let run = Run::with_input([Node::Each(Each { name, lane })], "7");
    let no_list = "Held p (the value is not a list of at most 1,000 items) stands";
    assert_eq!(run.row(), no_list);
}

#[test]
fn stp_002_a_step_that_is_done_once_waits_when_nobody_knows() {
    for answered in [unknown(), accident()] {
        let mut run = Run::new([made("reserve").into(), once("charge").tried(3).into()]);
        run.step("reserve", ok()).step("charge", answered);
        assert_eq!(run.next(), "held charge Unknown");
        run.settle("charge", Said::Happened(json("5")));
        assert_eq!(run.next(), "completed 5");
    }
}

#[test]
fn stp_003_an_accident_is_not_a_refusal() {
    for kind in [Kind::Repeatable, Kind::Tx, Kind::Rounds] {
        let mut run = Run::new([made("reserve").into(), step("charge", kind).tried(2).into()]);
        run.step("reserve", ok()).step("charge", accident());
        assert_eq!(run.next(), "run charge at 107");
        run.step("charge", unknown());
        assert_eq!(run.next(), "held charge Accident");
        run.settle("charge", Said::RunAgain);
        assert_eq!(run.next(), "run charge");
        run.step("charge", accident());
        assert_eq!(run.next(), "run charge at 107", "its attempts begin anew");
        // The last answer speaks for the attempts before it.
        run.step("charge", no());
        assert_eq!(run.next(), "undo reserve");
    }
}

#[test]
fn stp_004_a_refusal_goes_to_the_step_that_is_done_instead_and_then_back() {
    let steps = || {
        [
            made("reserve").into(),
            once("card").or_else("invoice", 2).into(),
        ]
    };
    let mut run = Run::new(steps());
    run.step("reserve", ok()).step("card", no());
    assert_eq!(run.next(), "run invoice");
    run.step("invoice", later());
    assert_eq!(run.next(), "run invoice at 100");
    run.step("invoice", no());
    assert_eq!(run.next(), "undo reserve");
    run.undo("reserve", ok());
    assert_eq!(run.next(), "failed invoice: no");

    let mut run = Run::new([
        once("card")
            .or_else("invoice", 1)
            .undone(UndoKind::Once)
            .into(),
        once("ship").into(),
    ]);
    run.step("card", no())
        .step("invoice", ok())
        .step("ship", no());
    assert_eq!(run.next(), "undo card", "one undo for both");
}

#[test]
fn stp_005_a_temporary_refusal_is_a_refusal_in_the_end() {
    let mut run = Run::new([once("charge").tried(3).into()]);
    run.step("charge", later()).step("charge", later());
    assert_eq!(run.next(), "run charge at 107");
    run.step("charge", later());
    assert_eq!(run.next(), "failed charge: later");
}

#[test]
fn stp_006_to_stop_when_asked_uses_no_attempt() {
    let mut run = Run::new([once("charge").tried(2).into()]);
    run.begin("charge")
        .request(Request::Pause)
        .answer("charge", Answered::Interrupted);
    run.request(Request::Resume)
        .step("charge", Answered::Stopped);
    assert_eq!(run.next(), "run charge");
    run.step("charge", Answered::Interrupted);
    assert_eq!(run.next(), "run charge at 107", "nobody asked");
    run.begin("charge")
        .request(Request::Cancel)
        .answer("charge", Answered::Interrupted);
    assert_eq!(run.next(), "cancelled by kim");

    let mut run = Run::new([step("charge", Kind::Repeatable).tried(2).into()]);
    run.step("charge", unknown())
        .step("charge", Answered::Interrupted);
    assert_eq!(
        run.next(),
        "held charge Accident",
        "the first attempt is still unknown"
    );
}

#[test]
fn stp_007_a_lost_runner_uses_no_attempt() {
    let mut run = Run::new([once("charge").tried(5).into()]);
    run.begin("charge").lose("charge");
    assert_eq!(run.next(), "held charge Lost");
    for kind in [Kind::Repeatable, Kind::Tx, Kind::Rounds] {
        let mut run = Run::new([step("charge", kind).tried(2).into()]);
        run.begin("charge")
            .lose("charge")
            .begin("charge")
            .lose("charge");
        assert_eq!(run.next(), "run charge at 100");
        run.step("charge", later());
        assert_eq!(run.next(), "run charge at 107", "both attempts were left");
        run.begin("charge").lose("charge");
        assert_eq!(run.next(), "held charge LostRepeatedly");
        run.settle("charge", Said::RunAgain)
            .begin("charge")
            .lose("charge");
        assert_eq!(run.next(), "run charge at 100");
    }
}

#[test]
fn stp_008_a_round_is_progress() {
    let mut run = Run::new([
        made("reserve").into(),
        step("clean", Kind::Rounds).tried(2).into(),
    ]);
    run.step("reserve", ok())
        .step("clean", accident())
        .begin("clean");
    run.state.progress(&run.plan, "clean").unwrap();
    run.answer("clean", accident());
    assert_eq!(run.next(), "run clean at 107");
    // The same from the journal, which knows the attempt of the last round.
    let find = |_: &str| Some(Arc::new(run.plan.clone()));
    let positions = BTreeMap::from([("clean".to_owned(), 2)]);
    assert_eq!(
        State::fold(find, &run.records, &positions).unwrap().state,
        run.state
    );
    run.step("clean", no());
    assert_eq!(run.next(), "held clean Partial");
    assert_eq!(run.row(), "Held clean (no) stands");
    assert!(
        run.refuses("clean", Said::DidNotHappen)
            && run.refuses("clean", Said::Happened(Json::null()))
    );
    run.settle("clean", Said::RunAgain).step("clean", ok());
    assert_eq!(run.next(), "completed null");
}

#[test]
fn stp_009_a_refusal_that_waits_for_a_person() {
    let mut run = Run::new([
        made("reserve").into(),
        Step {
            hold_on_refusal: true,
            ..once("charge")
        }
        .into(),
    ]);
    run.step("reserve", ok()).step("charge", no());
    assert_eq!(run.next(), "held charge Refused");
    assert_eq!(run.row(), "Held charge (no) stands");
    let mut again = run.clone();
    let key = again.key_of("charge");
    again.settle("charge", Said::RunAgain).begin("charge");
    assert_eq!(again.key_of("charge"), key, "it is the same effect");
    assert!(matches!(again.last(), Record::Began { attempt: 2, .. }));
    again.answer("charge", ok());
    assert_eq!(again.next(), "completed null");
    run.settle("charge", Said::DidNotHappen);
    assert_eq!(run.next(), "undo reserve");
    // What was refused last runs again, and not what it was done instead of.
    let mut run = Run::new([Step {
        hold_on_refusal: true,
        ..step("charge", Kind::Repeatable).or_else("invoice", 1)
    }
    .into()]);
    run.step("charge", no()).step("invoice", no());
    run.settle("invoice", Said::RunAgain).begin("invoice");
    let how = match run.last() {
        Record::Began { how, .. } => *how,
        other => panic!("{other:?}"),
    };
    assert_eq!(how, Kind::Once);
    // To stop is an answer too.
    let mut run = Run::new([Step {
        hold_on_refusal: true,
        ..once("charge")
    }
    .into()]);
    run.step("charge", no()).request(Request::Cancel);
    assert_eq!(run.next(), "cancelled by kim");
}

#[test]
fn stp_010_attempts_have_one_key() {
    let mut run = Run::new([made("charge").tried(2).into(), once("ship").into()]);
    run.step("charge", later())
        .step("charge", Answered::Stopped)
        .step("charge", ok())
        .step("ship", no());
    run.undo("charge", later()).undo("charge", no());
    run.settle("charge", Said::RunAgain).undo("charge", ok());
    let mut keys = BTreeMap::<String, Vec<(&str, u32)>>::new();
    for record in &run.records {
        match record {
            Record::Began {
                step, attempt, key, ..
            } => keys.entry(key.clone()).or_default().push((step, *attempt)),
            Record::UndoBegan { attempt, key, .. } => keys
                .entry(key.clone())
                .or_default()
                .push(("undo", *attempt)),
            _ => {}
        }
    }
    let mut attempts: Vec<_> = keys.into_values().collect();
    attempts.sort();
    let charge = vec![("charge", 1), ("charge", 2), ("charge", 3)];
    assert_eq!(
        attempts,
        [
            charge,
            vec![("ship", 1)],
            vec![("undo", 1), ("undo", 2), ("undo", 3)]
        ]
    );

    // It is the one in the journal, however this version would make one.
    let mut run = Run::new([made("charge").into(), once("ship").into()]);
    run.step("charge", ok()).step("ship", no());
    let mut began = run.state.begin_undo(&run.plan, &run.at("charge"), "k");
    if let Record::UndoBegan { key, .. } = &mut began {
        *key = "of before".into();
    }
    run.write([began]);
    let refused = run
        .state
        .answer_undo(&run.plan, &run.at("charge"), no(), NOW);
    run.write([refused]);
    run.settle("charge", Said::RunAgain).begin_undo("charge");
    assert!(matches!(run.last(), Record::UndoBegan { key, .. } if key == "of before"));
}

#[test]
fn stp_011_an_answer_that_comes_late() {
    let mut run = Run::new([made("charge").into(), once("ship").into()]);
    run.begin("charge").lose("charge");
    let lost = run.clone();
    run.late("charge", false, 2, ok());
    assert_eq!(run.next(), "held charge Lost", "of another attempt");
    run.late("charge", false, 1, Answered::Stopped);
    assert_eq!(run.next(), "held charge Lost", "no answer");
    run.late("charge", false, 1, ok());
    assert_eq!(run.next(), "run ship");
    run.late("charge", false, 1, no());
    assert!(
        matches!(run.last(), Record::Late { answer, attempt: 1, undo: false, .. } if answer == "refused")
    );
    assert_eq!(run.next(), "run ship");

    let mut run = lost;
    run.settle("charge", Said::RunAgain)
        .late("charge", false, 1, ok());
    assert_eq!(run.next(), "run charge", "a person has decided");

    let mut run = Run::new([once("charge").or_else("invoice", 1).into()]);
    run.begin("charge")
        .lose("charge")
        .settle("charge", Said::DidNotHappen)
        .begin("invoice")
        .lose("invoice");
    assert_eq!(run.state.at(&run.plan, "charge"), None);
    run.late("charge", false, 1, no());
    assert!(matches!(run.last(), Record::Late { step, .. } if step == "charge"));
    assert_eq!(run.next(), "held invoice Lost", "of the step before it");
    run.late("invoice", false, 1, ok());
    assert_eq!(run.next(), "completed null");

    let mut run = Run::new([made("charge").into(), once("ship").into()]);
    run.step("charge", ok())
        .step("ship", no())
        .begin_undo("charge")
        .lose_undo("charge");
    assert_eq!(run.next(), "undo held charge");
    run.late("charge", true, 2, ok());
    assert_eq!(run.next(), "undo held charge", "of another attempt");
    run.late("charge", true, 1, ok());
    assert_eq!(run.next(), "failed ship: no");
    run.write([Record::Ended(closed(kim()))]);
    run.late("charge", true, 1, ok());
    assert_eq!(run.next(), "ended");
}

#[test]
fn stp_012_what_a_person_can_say() {
    let mut run = Run::new([once("charge").into(), once("ship").into()]);
    assert!(run.refuses("charge", Said::RunAgain), "it does not wait");
    run.step("charge", unknown());
    assert!(run.refuses("ship", Said::RunAgain));
    run.settle("charge", Said::DidNotHappen);
    assert_eq!(
        run.next(),
        "failed charge: a person decided that it did not happen"
    );
    let mut run = Run::new([step("read", Kind::Tx).into()]);
    run.step("read", accident());
    assert!(
        run.refuses("read", Said::Happened(Json::null())),
        "it was rolled back"
    );
}

#[test]
fn stp_012_a_step_that_ended_its_transaction_itself() {
    for kind in [Kind::Tx, Kind::Rounds] {
        let mut run = Run::new([made("reserve").into(), step("write", kind).tried(5).into()]);
        run.step("reserve", ok()).begin("write");
        run.write([Record::Escaped {
            step: "write".into(),
            undo: false,
            reason: "COMMIT".into(),
        }]);
        assert_eq!(run.next(), "held write Unknown");
        run.request(Request::Cancel);
        assert_eq!(run.next(), "held write Unknown", "it may be there");
        let mut again = run.clone();
        again
            .settle("write", Said::RunAgain)
            .step("write", accident());
        assert_eq!(
            again.next(),
            "run write at 107",
            "the first one is still unknown"
        );
        run.settle("write", Said::Happened(Json::null()));
        assert_eq!(run.next(), "completed null");
    }
}

#[test]
fn stp_012_an_undo_that_ended_its_transaction_itself() {
    let undone = step("write", Kind::Tx).undone(UndoKind::Tx);
    let mut run = Run::new([undone.into(), once("charge").into()]);
    run.step("write", ok())
        .step("charge", no())
        .begin_undo("write");
    run.write([Record::Escaped {
        step: "write".into(),
        undo: true,
        reason: "COMMIT".into(),
    }]);
    assert_eq!(run.next(), "undo held write", "it may be undone");
    run.settle("write", Said::Happened(Json::null()));
    assert_eq!(run.next(), "failed charge: no");
}

#[test]
fn und_001_the_last_step_is_undone_first() {
    let mut run = Run::new([
        made("a").into(),
        once("b").into(),
        made("c").into(),
        made("d").into(),
    ]);
    run.step("a", ok())
        .step("b", ok())
        .step("c", ok())
        .step("d", no());
    assert_eq!(run.next(), "undo c");
    run.undo("c", ok());
    assert_eq!(run.next(), "undo a");
    run.begin_undo("a");
    assert_eq!(run.next(), "undo busy a");
}

#[test]
fn und_002_an_undo_that_does_not_work_stops_no_other() {
    let mut run = Run::new([
        made("a").into(),
        made("b").tried(2).into(),
        once("c").into(),
    ]);
    run.step("a", ok()).step("b", ok()).step("c", no());
    run.undo("b", later());
    assert_eq!(run.next(), "undo b");
    run.undo("b", later());
    assert_eq!(run.next(), "undo a");
    run.undo("a", ok());
    assert_eq!(run.next(), "undo held b");
}

#[test]
fn und_003_an_undo_whose_answer_is_lost() {
    let steps = |undo| [once("a").undone(undo).tried(2).into(), once("b").into()];
    for undo in [UndoKind::Once, UndoKind::Repeatable, UndoKind::Tx] {
        let mut run = Run::new(steps(undo));
        run.step("a", ok()).step("b", no());
        let next = if undo == UndoKind::Once {
            "undo held a"
        } else {
            "undo a"
        };
        let mut lost = run.clone();
        lost.begin_undo("a").lose_undo("a");
        assert_eq!(lost.next(), next);
        run.undo("a", accident());
        assert_eq!(run.next(), next);
        if undo != UndoKind::Once {
            run.undo("a", unknown());
            assert_eq!(run.next(), "undo held a", "its attempts are used up");
            lost.begin_undo("a")
                .lose_undo("a")
                .begin_undo("a")
                .lose_undo("a");
            assert_eq!(lost.next(), "undo held a", "it is what kills the runners");
        }
    }
}

#[test]
fn und_004_an_undo_is_what_it_began_as() {
    let mut run = Run::new([made("a").tried(9).into(), once("b").into()]);
    run.step("a", ok()).step("b", no()).begin_undo("a");
    // Nobody may adopt this; were it done, the journal would still say `once`.
    run.plan = plan(
        "w",
        [
            once("a").undone(UndoKind::Repeatable).tried(9).into(),
            once("b").into(),
        ],
    );
    run.lose_undo("a");
    assert_eq!(run.next(), "undo held a");
}

#[test]
fn und_005_what_a_person_can_say_about_an_undo() {
    let mut run = Run::new([made("a").into(), once("b").into()]);
    run.step("a", ok()).step("b", no()).undo("a", no());
    for (said, next) in [
        (Said::Happened(Json::null()), "failed b: no"),
        (Said::DidNotHappen, "failed b: no"),
        (Said::RunAgain, "undo a"),
    ] {
        let mut run = run.clone();
        run.settle("a", said);
        assert_eq!(run.next(), next);
    }
    let other = run.state.settle(&run.plan, "b", Said::RunAgain);
    assert!(other.is_err(), "only a waits");
    // To stop because of a pause is no failure; to stop for nothing is.
    run.settle("a", Said::RunAgain)
        .begin_undo("a")
        .request(Request::Pause);
    let record = run
        .state
        .answer_undo(&run.plan, &run.at("a"), Answered::Interrupted, NOW);
    assert_eq!(record, Record::UndoInterrupted { step: "a".into() });
    run.request(Request::Resume);
    let record = run
        .state
        .answer_undo(&run.plan, &run.at("a"), Answered::Interrupted, NOW);
    assert!(matches!(
        record,
        Record::UndoRefused {
            then: Then::Hold,
            ..
        }
    ));
    let record = run
        .state
        .answer_undo(&run.plan, &run.at("a"), Answered::Stopped, NOW);
    assert_eq!(record, Record::UndoInterrupted { step: "a".into() });
}

#[test]
fn can_001_it_is_too_late_to_cancel_what_has_succeeded() {
    let mut run = Run::new([made("a").into(), once("b").into()]);
    run.step("a", ok())
        .begin("b")
        .request(Request::Cancel)
        .answer("b", Answered::Ok(json("1")));
    assert_eq!(run.next(), "completed 1");
}

#[test]
fn can_002_it_finds_out_what_happened_before_it_undoes() {
    let mut run = Run::new([
        made("a").into(),
        step("b", Kind::Repeatable).tried(3).into(),
        once("c").into(),
    ]);
    run.step("a", ok())
        .step("b", accident())
        .request(Request::Cancel);
    assert_eq!(run.next(), "run b at 107", "it may have happened");
    let mut undone = run.clone();
    undone.step("b", no());
    assert_eq!(undone.next(), "undo a");
    run.step("b", ok());
    assert_eq!(run.next(), "undo a", "c does not begin");

    let mut run = Run::new([made("a").into(), once("b").into()]);
    run.step("a", ok())
        .step("b", unknown())
        .request(Request::Cancel);
    assert_eq!(run.next(), "held b Unknown");
    run.settle("b", Said::RunAgain);
    assert!(matches!(
        run.last(),
        Record::Settled {
            decision: Decision::RunAgain { finish: false },
            ..
        }
    ));

    // The runner is lost in the middle: the same, unless it is rolled back.
    for (kind, then) in [
        (Kind::Repeatable, "run b at 100"),
        (Kind::Tx, "undo a"),
        (Kind::Rounds, "undo a"),
    ] {
        let mut run = Run::new([made("a").into(), step("b", kind).into()]);
        run.step("a", ok())
            .begin("b")
            .lose("b")
            .request(Request::Cancel);
        assert_eq!(run.next(), then, "{kind:?}");
    }
}

#[test]
fn can_003_the_first_cause_wins() {
    let mut run = Run::new([made("a").into(), once("b").into()]);
    run.step("a", ok())
        .begin("b")
        .request(Request::Cancel)
        .answer("b", no());
    run.write([Record::Requested {
        what: Request::Cancel,
        by: Actor::library("deadline"),
    }]);
    run.undo("a", ok());
    assert_eq!(run.next(), "cancelled by kim");
    let mut run = Run::new([made("a").into(), once("b").into()]);
    run.step("a", ok())
        .step("b", no())
        .request(Request::Cancel)
        .undo("a", ok());
    assert_eq!(run.next(), "failed b: no");
}

#[test]
fn can_004_what_only_waits() {
    for kind in [Kind::Signal, Kind::Sleep] {
        let mut run = Run::new([step("w", kind).into()]);
        run.begin("w");
        assert_eq!(run.next(), "wait w");
        run.request(Request::Cancel);
        assert_eq!(run.next(), "drop w");
        run.write([Record::Interrupted { step: "w".into() }]);
        assert_eq!(run.next(), "cancelled by kim");
    }
    let mut run = Run::new([made("a").into(), step("c", Kind::Child).into()]);
    run.step("a", ok()).begin("c").request(Request::Cancel);
    assert_eq!(run.next(), "stop child c");
    run.write([Record::ToldChild { step: "c".into() }]);
    assert_eq!(run.next(), "wait c");
    let mut closed = run.clone();
    closed.answer("c", unknown());
    assert_eq!(
        closed.next(),
        "held c Unknown",
        "a closed child may have left effects"
    );
    run.answer("c", no());
    assert_eq!(run.next(), "undo a");
}

#[test]
fn can_005_what_is_done_in_part() {
    let part = |steps: Vec<Node>| {
        let mut run = Run::new(steps);
        if run.next() == "run a" {
            run.step("a", ok());
        }
        run.begin("r");
        run.state.progress(&run.plan, "r").unwrap();
        run.request(Request::Cancel)
            .answer("r", Answered::Interrupted);
        run
    };
    let rounds = || step("r", Kind::Rounds).into();
    assert_eq!(part(vec![rounds()]).next(), "cancelled by kim");
    assert_eq!(
        part(vec![once("a").into(), rounds()]).next(),
        "cancelled by kim"
    );
    let mut run = part(vec![made("a").into(), rounds()]);
    assert_eq!(run.next(), "held r Partial");
    assert_eq!(run.row(), "Held r (it is done in part) stands");
    run.settle("r", Said::RunAgain);
    assert_eq!(run.next(), "run r");
    let mut again = run.clone();
    again.request(Request::Cancel);
    assert_eq!(again.next(), "held r Partial", "cancelled once more");
    run.step("r", ok());
    assert_eq!(run.next(), "completed null");
}

#[test]
fn upg_005_what_is_done_in_part_and_gone() {
    let mut run = Run::new([step("r", Kind::Rounds).into(), once("b").into()]);
    run.begin("r");
    let new = plan("w", [once("b").into()]);
    let gone = [Names {
        removed: vec!["r".into()],
        ..Names::default()
    }];
    let nothing = Adoption::default();
    let adopt = |run: &Run| {
        let mut values = Written(&nothing);
        adopt(&run.plan, &new, &run.state, &gone, &mut values)
    };
    assert!(adopt(&run).is_ok(), "no round is done");
    run.state.progress(&run.plan, "r").unwrap();
    let misfit = adopt(&run).unwrap_err();
    assert_eq!((misfit.step.as_str(), misfit.why.as_str()), ("r", PART));
}

#[test]
fn can_006_a_stream_without_its_runner() {
    let steps = || [made("a").into(), step("s", Kind::Stream).into()];
    for lose in [false, true] {
        let mut run = Run::new(steps());
        run.step("a", ok()).begin("s");
        if lose {
            run.lose("s")
        } else {
            run.answer("s", Answered::Interrupted)
        };
        assert_eq!(run.next(), "undo a");
        run.undo("a", ok());
        assert_eq!(run.next(), "cancelled by ranvier:stream");
    }
    let mut run = Run::new(steps());
    run.begin("a").lose("a");
    assert_eq!(
        run.next(),
        "held a Lost",
        "what is before it is found out first"
    );
    run.late("a", false, 1, ok());
    assert_eq!(run.next(), "undo a");
    let mut run = Run::new(steps());
    run.step("a", ok())
        .step("s", Answered::Accident(Cause::Idle, "slow".into()))
        .undo("a", ok());
    let Answer::End(End::Failed(failed)) = &next(&run.plan, &run.state)[0] else {
        panic!("{}", run.next())
    };
    assert_eq!(failed.cause, Cause::Idle);
    // Once it has a result, nobody has to take anything any more.
    let after = [once("t").into()];
    let mut run = Run::new(steps().into_iter().chain(after));
    assert!(run.state.needs_consumer(&run.plan));
    run.step("a", ok()).begin("s");
    assert!(run.state.needs_consumer(&run.plan));
    run.answer("s", ok());
    assert!(!run.state.needs_consumer(&run.plan));
    run.begin("t").lose("t");
    assert_eq!(run.next(), "held t Lost");
    let mut run = Run::new([step("a", Kind::Repeatable).into(), once("b").into()]);
    run.begin("a").lose("a");
    assert_eq!(run.next(), "run a at 100", "it is no stream");
}

#[test]
fn pau_001_a_pause_begins_nothing() {
    let choose = Node::Choose(Choose {
        name: "c".into(),
        arms: vec![plan("x", [])],
    });
    let mut run = Run::new([made("a").into(), choose]);
    run.begin("a").request(Request::Pause);
    assert_eq!(run.next(), "busy a");
    run.answer("a", ok());
    assert_eq!(run.next(), "paused");
    run.request(Request::Resume);
    assert_eq!(run.next(), "choose c");
    run.request(Request::Pause).request(Request::Cancel);
    assert_eq!(run.next(), "undo a");
    run.request(Request::Pause);
    assert_eq!(run.next(), "paused");
}

#[test]
fn pau_002_what_can_be_closed() {
    let lanes = all(
        "both",
        [
            (plan("x", [once("a").into()]), false),
            (plan("y", [once("b").into()]), false),
        ],
    );
    let mut run = Run::new([lanes]);
    assert!(!may_close(&run.state.view(&run.plan)));
    run.step("both/x/a", unknown()).begin("both/y/b");
    assert!(
        !may_close(&run.state.view(&run.plan)),
        "the other lane still moves"
    );
    run.answer("both/y/b", Answered::Stopped)
        .request(Request::Pause);
    assert!(may_close(&run.state.view(&run.plan)));
    run.settle("both/x/a", Said::RunAgain);
    assert!(!may_close(&run.state.view(&run.plan)), "it is only paused");
}

#[test]
fn lan_001_lanes_go_on_by_themselves() {
    let lanes = all(
        "both",
        [
            (plan("x", [once("a").into(), once("b").into()]), false),
            (plan("y", [once("a").into()]), false),
        ],
    );
    let mut run = Run::new([lanes, once("c").into()]);
    assert_eq!(run.next(), "run both/x/a, run both/y/a");
    run.step("both/y/a", unknown()).step("both/x/a", ok());
    assert_eq!(run.next(), "run both/x/b, held both/y/a Unknown");
    run.step("both/x/b", Answered::Ok(json("1")))
        .settle("both/y/a", Said::Happened(json("2")));
    assert_eq!(run.next(), "run c");
    assert_eq!(run.state.root.output().text(), "[1,2]");
}

#[test]
fn lan_002_the_refusal_of_an_optional_lane() {
    let lanes = all(
        "both",
        [
            (plan("x", [made("a").into(), once("b").into()]), true),
            (plan("y", [once("a").into()]), true),
        ],
    );
    let mut run = Run::new([made("first").into(), lanes, once("c").into()]);
    run.step("first", ok())
        .step("both/x/a", ok())
        .step("both/x/b", no());
    assert_eq!(run.next(), "run both/y/a, undo both/x/a");
    run.step("both/y/a", Answered::Ok(json("2")));
    assert_eq!(run.next(), "undo both/x/a");
    run.undo("both/x/a", ok());
    assert_eq!(run.next(), "run c");
    assert_eq!(
        run.state.root.output().text(),
        r#"[{"Err":{"reason":"no","step":"both/x/b"}},{"Ok":2}]"#
    );
    // Later the lane that failed has nothing left to undo.
    run.step("c", no());
    assert_eq!(run.next(), "undo first");
}

#[test]
fn lan_003_the_refusal_of_a_lane_stops_the_others() {
    let lanes = all(
        "both",
        [
            (plan("x", [made("a").into(), once("b").into()]), false),
            (plan("y", [made("a").into(), once("b").into()]), false),
        ],
    );
    let mut run = Run::new([made("first").into(), lanes]);
    run.step("first", ok())
        .step("both/x/a", ok())
        .begin("both/y/a")
        .step("both/x/b", no());
    assert_eq!(run.next(), "busy both/y/a");
    run.answer("both/y/a", ok());
    assert_eq!(
        run.next(),
        "undo both/x/a, undo both/y/a",
        "together, as they were done"
    );
    run.undo("both/x/a", ok()).undo("both/y/a", ok());
    assert_eq!(run.next(), "undo first");
}

#[test]
fn lan_004_a_lane_for_every_item() {
    let each = |optional| {
        let lane = LanePlan {
            plan: plan("pack", [once("a").into()]),
            optional,
        };
        Node::Each(Each {
            name: "p".into(),
            lane,
        })
    };
    let mut run = Run::with_input([each(false)], r#"["x",{"y":1.50}]"#);
    assert_eq!(run.next(), "run p/0/a, run p/1/a");
    let input = |run: &Run, lane| {
        run.state.root.sub.as_ref().unwrap().lanes[lane as usize]
            .input
            .clone()
    };
    assert_eq!(input(&run, 1).text(), r#"{"y":1.50}"#);
    run.step("p/1/a", Answered::Ok(json("1")))
        .step("p/0/a", Answered::Ok(json("0")));
    assert_eq!(run.next(), "completed [0,1]");
    assert_eq!(Run::with_input([each(true)], "[]").next(), "completed []");
    let list = |length: usize| format!("[{}0]", "0,".repeat(length - 1));
    assert_eq!(
        next(
            &Run::with_input([each(false)], &list(1000)).plan,
            &Run::with_input([each(false)], &list(1000)).state
        )
        .len(),
        1000
    );
    for input in ["7", &list(1001)] {
        let mut run = Run::with_input([each(false)], input);
        assert_eq!(run.next(), "no lanes p");
        assert!(may_close(&run.state.view(&run.plan)));
        run.request(Request::Cancel);
        assert_eq!(run.next(), "cancelled by kim");
    }
    for lane in ["p/2/a", "p/01/a", "p/x/a", "p/-1/a"] {
        assert_eq!(
            Run::with_input([each(false)], "[1,2]")
                .state
                .at(&run.plan, lane),
            None,
            "{lane}"
        );
    }
}

#[test]
fn upg_004_the_values_of_lanes_and_of_a_choice() {
    let choice = Node::Choose(Choose {
        name: "c".into(),
        arms: vec![plan("x", [once("a").into()])],
    });
    let lanes = all("l", [(plan("y", [once("a").into()]), false)]);
    let mut run = Run::new([choice, lanes, once("b").into()]);
    run.write([Record::Chose {
        step: "c".into(),
        arm: "x".into(),
    }]);
    let same = |run: &Run| {
        let nothing = Adoption::default();
        let mut values = Written(&nothing);
        adopt(&run.plan, &run.plan, &run.state, &[], &mut values).unwrap()
    };
    run.step("c/x/a", Answered::Ok(json("4")));
    assert_eq!(same(&run), run.state);
    assert_eq!(run.state.root.input_of(1).text(), "4");
    run.step("l/y/a", Answered::Ok(json("5")));
    assert_eq!(same(&run), run.state);
    assert_eq!(run.state.root.input_of(2).text(), "[5]");
}

#[test]
fn jrn_005_what_a_later_version_wrote_after_the_end() {
    let mut run = Run::new([once("a").into()]);
    run.step("a", ok());
    run.write([Record::Ended(End::Completed {
        value: Json::null(),
    })]);
    let unread = Record::Unread("a kind of the future".into());
    let unfit = run.state.apply(&run.plan, &unread).unwrap_err();
    assert_eq!(unfit.why, "a kind of the future");
}

#[test]
fn wai_002_a_signal_for_what_is_passed_or_was_not_chosen() {
    let asks = |signal: &str| plan("ask", [step(signal, Kind::Signal).into()]);
    let choice = Node::Choose(Choose {
        name: "c".into(),
        arms: vec![asks("maybe"), plan("not", [once("a").into()])],
    });
    let mut run = Run::new([all("l", [(asks("go"), false)]), choice, once("b").into()]);
    let is_over = |run: &Run, signal| {
        let place = run.state.place_of(&run.plan, signal, None);
        place.unwrap().is_over
    };
    assert!(!is_over(&run, "go") && !is_over(&run, "maybe"));
    run.step("l/ask/go", ok());
    assert!(is_over(&run, "go") && !is_over(&run, "maybe"));
    run.write([Record::Chose {
        step: "c".into(),
        arm: "not".into(),
    }]);
    assert_eq!(run.next(), "run c/not/a", "it goes on without an answer");
    assert!(is_over(&run, "maybe"));
}

#[test]
fn lan_005_a_choice_is_made_once() {
    let arms = |names: [&str; 2]| {
        let arms = names.map(|name| plan(name, [once("a").into()])).into();
        Node::Choose(Choose {
            name: "c".into(),
            arms,
        })
    };
    let mut run = Run::with_input([arms(["x", "y"])], "3");
    assert_eq!(run.next(), "choose c");
    run.write([Record::Chose {
        step: "c".into(),
        arm: "y".into(),
    }]);
    assert_eq!(run.next(), "run c/y/a");
    assert_eq!(run.state.lane(&run.plan, &[(0, 0)]).1.input.text(), "3");
    let unfit = run.state.clone().apply(
        &run.plan,
        &Record::Chose {
            step: "c".into(),
            arm: "x".into(),
        },
    );
    assert!(unfit.is_err());
    assert_eq!(
        run.adopt([arms(["y", "x"])]),
        Ok("run c/y/a".into()),
        "by its name"
    );
    assert_eq!(run.adopt([arms(["x", "z"])]), Err("c".into()));
    run.step("c/y/a", Answered::Ok(json("4")));
    assert_eq!(run.next(), "completed 4", "the value of the arm itself");
}

#[test]
fn adp_001_what_is_done_stays_as_it_was() {
    let lanes = |a: &str, b: &str, optional| {
        all(
            "both",
            [
                (plan(a, [once("x").into()]), optional),
                (plan(b, [once("y").into()]), false),
            ],
        )
    };
    let mut run = Run::new([
        made("a").into(),
        once("b").or_else("c", 1).into(),
        lanes("l", "m", false),
    ]);
    run.step("a", ok())
        .step("b", no())
        .step("c", ok())
        .step("both/l/x", ok());
    let b = || once("b").or_else("c", 1).into();
    assert_eq!(
        run.adopt([made("a").into(), b(), lanes("l", "m", false)]),
        Ok("run both/m/y".into())
    );
    assert_eq!(
        run.adopt([made("z").into(), b(), lanes("l", "m", false)]),
        Err("a".into())
    );
    assert_eq!(
        run.adopt([once("a").into(), b(), lanes("l", "m", false)]),
        Err("a".into())
    );
    assert_eq!(
        run.adopt([made("a").into(), once("b").into(), lanes("l", "m", false)]),
        Err("b".into())
    );
    assert_eq!(
        run.adopt([
            made("a").into(),
            once("b").or_else("z", 1).into(),
            lanes("l", "m", false)
        ]),
        Err("b".into())
    );
    assert_eq!(
        run.adopt([made("a").into(), b(), lanes("m", "l", false)]),
        Err("both".into())
    );
    assert_eq!(
        run.adopt([made("a").into(), b(), lanes("l", "m", true)]),
        Err("both".into())
    );
    assert_eq!(run.adopt([made("a").into(), b()]), Err("both".into()));
    assert_eq!(run.adopt([made("a").into()]), Err("b".into()));
}

#[test]
fn adp_001_the_lanes_of_a_list() {
    let each = |name: &str, optional| {
        Node::Each(Each {
            name: name.into(),
            lane: LanePlan {
                plan: plan("item", [once("x").into()]),
                optional,
            },
        })
    };
    let mut run = Run::with_input([each("l", true)], "[1, 2]");
    run.step("l/1/x", ok());
    let next = run.next();
    assert_eq!(run.adopt([each("l", true)]), Ok(next));
    assert_eq!(run.adopt([each("l", false)]), Err("l".into()));
    assert_eq!(run.adopt([each("m", true)]), Err("l".into()));
}

#[test]
fn adp_002_what_is_under_way_keeps_its_kind() {
    let mut run = Run::new([made("a").into(), step("b", Kind::Tx).into()]);
    run.step("a", ok()).begin("b");
    let with = |undo, b| [once("a").undone(undo).into(), Node::from(b)];
    assert_eq!(
        run.adopt(with(UndoKind::Repeatable, step("b", Kind::Tx))),
        Ok("busy b".into())
    );
    assert_eq!(
        run.adopt(with(UndoKind::Once, step("b", Kind::Repeatable))),
        Err("b".into())
    );
    run.answer("b", Answered::Stopped);
    assert_eq!(
        run.adopt(with(UndoKind::Once, step("b", Kind::Repeatable))),
        Ok("run b".into())
    );
    assert_eq!(
        run.adopt(with(UndoKind::Once, step("z", Kind::Tx))),
        Err("b".into()),
        "it has records"
    );
    let mut held = Run::new([Step {
        hold_on_refusal: true,
        ..once("b")
    }
    .into()]);
    held.step("b", no());
    assert_eq!(held.adopt([once("z").into()]), Err("b".into()));
    assert_eq!(
        held.adopt([step("b", Kind::Tx).into()]),
        Ok("held b Refused".into())
    );
    run.step("b", no()).begin_undo("a");
    assert_eq!(
        run.adopt(with(UndoKind::Repeatable, step("b", Kind::Tx))),
        Err("a".into())
    );
    run.lose_undo("a");
    assert_eq!(
        run.adopt(with(UndoKind::Repeatable, step("b", Kind::Tx))),
        Ok("undo held a".into())
    );
}

#[test]
fn adp_003_what_has_not_begun_may_be_anything() {
    let lanes = |x: &[&str]| {
        let x = plan("x", x.iter().map(|name| once(name).into()));
        all("both", [(x, false), (plan("y", [once("a").into()]), false)])
    };
    let mut run = Run::new([made("a").into(), lanes(&["a"])]);
    run.step("a", ok());
    assert_eq!(run.adopt([made("a").into()]), Ok("completed null".into()));
    assert_eq!(
        run.adopt([made("a").into(), once("b").into()]),
        Ok("run b".into())
    );
    run.begin("both/x/a");
    assert_eq!(
        run.adopt([made("a").into(), lanes(&["a", "b"])]),
        Ok("busy both/x/a, run both/y/a".into())
    );
    run.answer("both/x/a", ok());
    assert_eq!(
        run.adopt([made("a").into(), lanes(&["a", "b"])]),
        Err("both".into())
    );
    assert_eq!(
        run.adopt([made("a").into(), lanes(&["z"])]),
        Err("both/x/a".into())
    );
    run.step("both/y/a", ok());
    let more = [made("a").into(), lanes(&["a"]), once("b").into()];
    assert_eq!(run.adopt(more), Ok("run b".into()));

    // A step that was refused may be gone. The refusal stays.
    let mut run = Run::new([made("a").into(), once("b").or_else("c", 1).into()]);
    run.step("a", ok()).step("b", no()).step("c", no());
    assert_eq!(run.adopt([made("a").into()]), Ok("undo a".into()));
    let mut run = Run::new([once("a").into(), once("b").into()]);
    run.step("a", ok())
        .begin("b")
        .request(Request::Cancel)
        .answer("b", no());
    assert_eq!(run.adopt([once("a").into()]), Ok("cancelled by kim".into()));
}
