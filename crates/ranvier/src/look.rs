//! What people see of executions.

#[cfg(test)]
mod leads;
#[cfg(test)]
mod tests;

use crate::caller::{Actor, Caller};
use crate::client::Client;
use crate::json::Json;
use crate::machine::decide::Said;
use crate::machine::next::{Answer, next};
use crate::machine::plan::{Kind, Node, Plan};
use crate::machine::record::{self, Deed, Record};
use crate::machine::state::{Done, Folded, Lane, UndoState};
use crate::machine::view::Phase;
use crate::operate::{Action, idempotency_key, is_given, may_run_again, settled, shown};
use crate::store::{Loaded, Store, StoreError, read};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::time::Duration;

/// Which executions to [`list`](Client::list). Without anything, that is all of
/// them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    /// Those of this workflow.
    pub workflow: Option<String>,
    /// Those that stand like this.
    pub state: Option<Phase>,
    /// Those of this tenant. A caller of a tenant sees only its own anyway.
    pub tenant: Option<String>,
    /// Those that were started for a step of this one.
    pub parent: Option<String>,
    /// Those that have not ended.
    pub unfinished: bool,
    /// Those that nothing was written to for so long.
    pub unchanged_for: Option<Duration>,
    /// Those with an id after this one, see [`List::next`].
    pub after: String,
    /// At most so many, from 1 to 500.
    pub limit: usize,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            workflow: None,
            state: None,
            tenant: None,
            parent: None,
            unfinished: false,
            unchanged_for: None,
            after: String::new(),
            limit: 50,
        }
    }
}

/// Some executions, in the order of their ids.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct List {
    /// Each in a few words.
    pub executions: Vec<Summary>,
    /// If there are more: what [`Filter::after`] is for the next ones.
    pub next: Option<String>,
}

/// One execution in a few words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Summary {
    /// The id it was started with.
    pub id: String,
    /// The name of its workflow.
    pub workflow: String,
    /// How it stands.
    pub state: Phase,
    /// The address of the step this is about.
    pub step: Option<String>,
    /// Why it does not go on.
    pub reason: Option<String>,
    /// Who started it.
    pub caller: Actor,
    /// The tenant it belongs to.
    pub tenant: Option<String>,
    /// The execution that has a step that waits for it.
    pub parent: Option<String>,
    /// How often it was written. An action names the revision it is about.
    pub revision: u64,
    /// When it was started, in milliseconds since 1970.
    pub started_at: i64,
    /// When it was last written.
    pub updated_at: i64,
    /// When it ended.
    pub ended_at: Option<i64>,
}

impl Summary {
    pub(crate) fn of(loaded: &Loaded) -> Self {
        let (caller, parent) = match loaded.records.first() {
            Some(Record::Started(started)) => (started.caller.clone(), started.parent.clone()),
            _ => (Caller::new(""), None),
        };
        let (started, updated, ended) = loaded.times;
        Self {
            id: loaded.id.clone(),
            workflow: loaded.workflow.clone(),
            state: loaded.head.phase,
            step: loaded.head.step.clone(),
            reason: loaded.head.reason.clone(),
            caller: caller.actor(),
            tenant: caller.tenant,
            parent,
            revision: loaded.revision,
            started_at: started.0,
            updated_at: updated.0,
            ended_at: ended.map(|time| time.0),
        }
    }
}

/// Where an execution stands, and what can be done about it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Explanation {
    /// The execution itself.
    pub summary: Summary,
    /// Every step, those of the lanes that have begun too.
    pub steps: Vec<StepState>,
    /// What a person can do now.
    pub offers: Vec<Offer>,
    /// The steps that wait for something else than a person.
    pub awaited: Vec<Awaited>,
    /// What waits for approval.
    pub proposal: Option<Proposal>,
    /// Why nobody can say more than the summary, if that is so: the values are
    /// encrypted with a key that this process does not have, or the journal
    /// cannot be read.
    pub unread: Option<String>,
}

/// How far a step has come.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct StepState {
    /// The address of the step, or of lanes that have not begun.
    pub step: String,
    /// `not_started`, `running`, `waiting` for the next attempt or for what it is
    /// about, `completed`, `refused`, `unknown` if it may have happened,
    /// `partial` if some rounds of it are done, and once it completed `undoing`,
    /// `undone`, `undo_failed`, or `left` if a person decided to leave it as it
    /// is.
    pub state: &'static str,
    /// What the last attempt or a person said about it.
    pub reason: Option<String>,
}

fn steps(lane: &Lane, plan: &Plan, prefix: &str, found: &mut Vec<StepState>) {
    for (index, node) in plan.nodes.iter().enumerate() {
        let step = format!("{prefix}{}", lane.name(plan, index));
        if let Some(sub) = lane.sub_at(index) {
            for (number, (plan, lane, _)) in sub.parts(node).enumerate() {
                let name = sub.name(node, number);
                steps(lane, plan, &format!("{step}/{name}/"), found);
            }
            continue;
        }
        let now = &lane.now;
        let (state, reason) = match lane.done.get(index) {
            Some(Done::Step { undo, .. }) => {
                let state = match undo.state {
                    UndoState::Due if undo.attempt == 0 => "completed",
                    UndoState::Due => "undoing",
                    UndoState::Did => "undone",
                    UndoState::Held | UndoState::Lost => "undo_failed",
                    UndoState::Waived => "left",
                };
                (state, &undo.reason)
            }
            _ if index != lane.at || !matches!(node, Node::Step(_)) => ("not_started", &None),
            _ => {
                let state = match now.kind {
                    _ if now.refused => "refused",
                    Some(kind) if now.open && !kind.waits() => "running",
                    _ if now.moved => "partial",
                    _ if now.unsure => "unknown",
                    _ if now.held.is_some() => "refused",
                    None => "not_started",
                    _ => "waiting",
                };
                (state, &now.reason)
            }
        };
        found.push(StepState {
            step,
            state,
            reason: reason.clone(),
        });
    }
}

/// An action that is possible.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Offer {
    /// `happened`, `did_not_happen` or `run_again` about a step, or `close` or
    /// `restart` about the execution.
    pub action: &'static str,
    /// The address of the step.
    pub step: Option<String>,
    /// Why somebody may want this.
    pub reason: Option<String>,
    /// Whether it is about the undo of the step.
    pub undo: bool,
    /// The key the step or the undo has given to whoever takes its effect: ask
    /// them with it what happened.
    pub idempotency_key: Option<String>,
    /// Whether another person has to approve it.
    pub needs_approval: bool,
    /// What follows from a decision about a step. It is left out if there are
    /// more than twenty to decide on.
    pub leads_to: Option<Prospect>,
}

/// Where an execution comes to without doing another step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Prospect {
    /// How it stands then.
    pub state: Phase,
    /// The address of the step this is about: the next one, if it goes on.
    pub step: Option<String>,
    /// The steps it undoes on the way, if every undo works.
    pub undoes: Vec<String>,
}

fn prospect(folded: &Folded, step: &str, undo: bool, decision: record::Decision) -> Prospect {
    let Folded { plan, state, .. } = folded;
    let mut state = state.clone();
    // What gives another value to a step that is done changes nothing here.
    _ = state.apply(
        plan,
        &Record::Settled {
            step: step.to_owned(),
            undo,
            decision,
            by: Actor::library("explain"),
            reason: String::new(),
            approved_by: None,
        },
    );
    let mut undoes = Vec::new();
    loop {
        let mut goes_on = false;
        for answer in next(plan, &state) {
            let record = match answer {
                Answer::Undo { at, .. } => {
                    let step = state.address(plan, &at);
                    undoes.push(step.clone());
                    Record::UndoSucceeded { step }
                }
                Answer::Drop { at } => Record::Interrupted {
                    step: state.address(plan, &at),
                },
                // It waits for the child then.
                Answer::StopChild { at } => Record::ToldChild {
                    step: state.address(plan, &at),
                },
                Answer::End(end) => Record::Ended(end),
                _ => continue,
            };
            goes_on |= state.apply(plan, &record).is_ok();
        }
        if !goes_on {
            let view = state.view(plan);
            return Prospect {
                state: view.phase,
                step: view.step,
                undoes,
            };
        }
    }
}

/// More than this many steps that wait are not looked at one by one.
const FEW: usize = 20;

fn offers(folded: &Folded, records: &[Record]) -> Vec<Offer> {
    let waits = folded.state.view(&folded.plan).waits;
    let mut asked: Vec<_> = waits.into_iter().map(|it| (it.step, it.reason)).collect();
    let given: BTreeSet<_> = records.iter().filter_map(Record::given_to).collect();
    let given = given.into_iter().filter(|step| is_given(records, step));
    let unused = "a person gave its value, and nothing has used it yet";
    asked.extend(given.map(|step| (step.to_owned(), unused.to_owned())));
    let (is_few, mut offers) = (asked.len() <= FEW, Vec::new());
    for (step, reason) in asked {
        // Whatever comes next can take a list with one item as well as any other
        // value that is not known.
        let value = Json::list([Json::null()]);
        for (action, said) in [
            ("happened", Said::Happened(value)),
            ("did_not_happen", Said::DidNotHappen),
            ("run_again", Said::RunAgain),
        ] {
            let Ok((undo, decision)) = settled(folded, records, &step, said) else {
                continue;
            };
            offers.push(Offer {
                action,
                step: Some(step.clone()),
                reason: Some(reason.clone()),
                undo,
                idempotency_key: idempotency_key(folded, &step, undo),
                needs_approval: !may_run_again(folded, &step, undo, &decision),
                leads_to: is_few.then(|| prospect(folded, &step, undo, decision)),
            });
        }
    }
    offers
}

/// A step that waits for a signal, a time or another execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Awaited {
    /// The address of the step.
    pub step: String,
    /// `signal`, `time` or `execution`.
    pub what: &'static str,
    /// When it is over, in milliseconds since 1970.
    pub until: Option<i64>,
    /// The id of the other execution. If that one waits for a person, its own
    /// explanation says why.
    pub execution: Option<String>,
}

fn awaited(folded: &Folded) -> Vec<Awaited> {
    let Folded { plan, state, .. } = folded;
    let of = |answer| match answer {
        Answer::Wait { at, until } => {
            let now = &state.lane(plan, &at.path).1.now;
            Some(Awaited {
                step: state.address(plan, &at),
                what: match now.kind {
                    Some(Kind::Signal) => "signal",
                    Some(Kind::Sleep) => "time",
                    _ => "execution",
                },
                until: until.map(|time| time.0),
                execution: now.child.clone(),
            })
        }
        _ => None,
    };
    next(plan, state).into_iter().filter_map(of).collect()
}

/// An action that waits for the approval of another person.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Proposal {
    /// What is to be done, with every value.
    pub action: Action,
    /// Who proposed it.
    pub by: Actor,
    /// Why.
    pub reason: String,
}

/// Something that was written to a journal. It has no values: those are for the
/// steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Event {
    /// When, in milliseconds since 1970.
    pub at: i64,
    /// The kind of the record, such as `began`, `succeeded`, `settled` or
    /// `ended`, or `unread` if this version cannot read it.
    pub what: String,
    /// What the kind does not say: what was requested, decided or proposed, how
    /// it ended, or the runner that was lost.
    pub detail: Option<String>,
    /// The address of the step.
    pub step: Option<String>,
    /// Which attempt it was.
    pub attempt: Option<u32>,
    /// Whether it is about the undo of the step.
    pub undo: bool,
    /// What the step or the person said.
    pub reason: Option<String>,
    /// Who did it.
    pub by: Option<Actor>,
    /// Who approved it.
    pub approved_by: Option<Actor>,
    /// Another execution: the one that was started for the step, the one this
    /// was started for, or the one that does the other again.
    pub execution: Option<String>,
}

impl Event {
    fn of(record: &Record, at: i64) -> Self {
        if let Record::Unread(why) = record {
            return Self {
                at,
                what: "unread".to_owned(),
                reason: Some(why.clone()),
                ..Self::default()
            };
        }
        let row = record.row().expect("it was read from this");
        let mut body: Map<String, Value> = row.body.read().unwrap_or_default();
        // What is one of several things is a word, or an object with one name.
        let mut inner = match record {
            Record::Ended(_) => Some(Value::Object(std::mem::take(&mut body))),
            _ => body.remove("what").or_else(|| body.remove("decision")),
        };
        let mut words = Vec::new();
        while let Some(value) = inner.take() {
            match value {
                Value::String(word) => words.push(word),
                Value::Object(of) => {
                    for (word, more) in of {
                        words.push(word);
                        body.extend(more.as_object().cloned().unwrap_or_default());
                    }
                    inner = body.remove("decision");
                }
                _ => {}
            }
        }
        let text = |names: &[&str]| {
            let found = names.iter().find_map(|name| body.get(*name)?.as_str());
            found.map(ToOwned::to_owned)
        };
        let number = body.get("attempt").and_then(Value::as_u64);
        let who = |name| serde_json::from_value(body.get(name)?.clone()).ok();
        Self {
            at,
            what: row.kind,
            detail: match words.is_empty() {
                true => text(&["how", "arm", "answer", "runner"]),
                false => Some(words.join(" ")),
            },
            step: text(&["step"]),
            attempt: number.and_then(|number| u32::try_from(number).ok()),
            undo: body.get("undo") == Some(&Value::Bool(true)),
            reason: text(&["reason"]),
            by: who("by").or_else(|| who("caller")),
            approved_by: who("approved_by"),
            execution: text(&["id", "child", "restarts", "parent"]),
        }
    }
}

impl<S: Store> Client<S> {
    /// Some executions, in the order of their ids. For the next ones, ask again
    /// with [`List::next`].
    ///
    /// It looks through all executions that have ended if the filter lets any of
    /// them through, and through the others only if it does not.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached.
    pub async fn list(&self, filter: &Filter) -> Result<List, StoreError> {
        let tenant = self.tenant()?;
        let limit = filter.limit.clamp(1, 500);
        let is_open = filter.state.is_some_and(|state| !state.has_ended());
        let one_more = Filter {
            limit: limit + 1,
            unfinished: filter.unfinished || is_open,
            ..filter.clone()
        };
        let mut executions = self.store.list(&one_more, tenant).await?;
        let has_more = executions.len() > limit;
        executions.truncate(limit);
        let last = executions.last().filter(|_| has_more);
        Ok(List {
            next: last.map(|last| last.id.clone()),
            executions,
        })
    }

    /// What has happened to an execution, from the beginning.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn history(&self, id: &str) -> Result<Vec<Event>, StoreError> {
        let loaded = self.find(id).await?;
        let times = self.store.times(id).await?;
        let records = loaded.records.iter().zip(times);
        Ok(records.map(|(record, at)| Event::of(record, at)).collect())
    }

    /// Where an execution stands and what can be done about it.
    ///
    /// # Errors
    ///
    /// If the store cannot be reached or there is no such execution.
    pub async fn explain(&self, id: &str) -> Result<Explanation, StoreError> {
        let mut loaded = self.find(id).await?;
        let mut explanation = Explanation {
            summary: Summary::of(&loaded),
            steps: Vec::new(),
            offers: Vec::new(),
            awaited: Vec::new(),
            proposal: None,
            unread: None,
        };
        let mut streams = false;
        match read(&self.store, None, &mut loaded).await {
            Ok(folded) => {
                streams = folded.plan.stream().is_some();
                let found = &mut explanation.steps;
                steps(&folded.state.root, &folded.plan, "", found);
                explanation.offers = offers(&folded, &loaded.records);
                explanation.awaited = awaited(&folded);
            }
            Err(StoreError::Unavailable) => return Err(StoreError::Unavailable),
            Err(error) => explanation.unread = Some(error.to_string()),
        }
        let whole = match loaded.head.phase {
            _ if loaded.head.may_close() => Some(("close", true)),
            _ if !streams && loaded.may_be_done_again() => Some(("restart", false)),
            _ => None,
        };
        let whole = whole.map(|(action, needs_approval)| Offer {
            action,
            step: None,
            reason: loaded.head.reason.clone(),
            undo: false,
            idempotency_key: None,
            needs_approval,
            leads_to: None,
        });
        explanation.offers.extend(whole);
        explanation.proposal = match loaded.records.last() {
            // Without its value it is no proposal.
            Some(Record::Proposed {
                what: Deed::Settle { .. },
                ..
            }) if explanation.unread.is_some() => None,
            Some(Record::Proposed { what, by, reason }) => Some(Proposal {
                action: shown(what),
                by: by.clone(),
                reason: reason.clone(),
            }),
            _ => None,
        };
        Ok(explanation)
    }
}
