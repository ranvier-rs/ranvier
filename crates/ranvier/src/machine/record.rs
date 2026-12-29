//! What is written to the journal. The names and fields here are the format of
//! the store: a change is a new format.

use super::adopt::Adoption;
use super::plan::{Kind, UndoKind};
use crate::caller::{Actor, Caller};
use crate::json::Json;
use serde::{Deserialize, Serialize};
use std::borrow::Borrow;

/// Milliseconds since 1970, by the clock of the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Time(pub(crate) i64);

impl Time {
    /// Longer ago than anything else.
    pub(crate) const AT_ONCE: Self = Self(0);
}

/// One thing that happened. `step` is always the address of a step: names
/// joined by `/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "body", rename_all = "snake_case")]
pub(crate) enum Record {
    Started(Started),
    /// Written before the effect. An attempt without an answer is a question.
    Began {
        step: String,
        attempt: u32,
        /// Holds for this attempt, whatever a later definition says.
        how: Kind,
        /// The same for all attempts of the step.
        key: String,
        /// When a wait is over.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<Time>,
        /// The execution a child step waits for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<String>,
    },
    Chose {
        step: String,
        arm: String,
    },
    Succeeded {
        step: String,
        value: Json,
    },
    /// It surely did not happen.
    Refused {
        step: String,
        reason: String,
        then: Then,
    },
    /// It may have happened, or it was a transaction that was rolled back by an
    /// accident: a panic, the time limit, a value that cannot be written.
    Unknown {
        step: String,
        reason: String,
        then: Then,
    },
    /// It was a transaction, and ended it itself: what it did may be there.
    Escaped {
        step: String,
        #[serde(default, skip_serializing_if = "is_false")]
        undo: bool,
        reason: String,
    },
    /// It stopped without an effect because it was asked to.
    Interrupted {
        step: String,
    },
    /// The runner died, or forgot the attempt.
    Lost {
        step: String,
        runner: String,
        then: Then,
    },
    UndoBegan {
        step: String,
        attempt: u32,
        how: UndoKind,
        key: String,
    },
    UndoSucceeded {
        step: String,
    },
    UndoRefused {
        step: String,
        reason: String,
        then: Then,
    },
    UndoUnknown {
        step: String,
        reason: String,
        then: Then,
    },
    UndoInterrupted {
        step: String,
    },
    UndoLost {
        step: String,
        runner: String,
        then: Then,
    },
    /// The child was asked to cancel.
    ToldChild {
        step: String,
    },
    Requested {
        what: Request,
        by: Actor,
    },
    Signalled {
        step: String,
        value: Json,
        by: Caller,
    },
    /// From here on the definition is the one with this fingerprint.
    Adopted {
        plan: String,
        #[serde(default, skip_serializing_if = "Adoption::is_empty")]
        with: Adoption,
    },
    /// What a person would do, if another person agrees. It changes nothing.
    Proposed {
        what: Deed,
        by: Actor,
        reason: String,
    },
    /// The proposal before it is off.
    Rejected {
        by: Actor,
        reason: String,
    },
    /// What a person decided about a step that waited for one. If it was
    /// approved, the reason is that of the approval, and the proposal is the
    /// record before. A second one for the same step replaces the value of the
    /// first one, which nothing has used.
    Settled {
        step: String,
        #[serde(default, skip_serializing_if = "is_false")]
        undo: bool,
        decision: Decision,
        by: Actor,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_by: Option<Actor>,
    },
    /// An answer to an attempt that was closed without it. It changes nothing.
    Late {
        step: String,
        #[serde(default, skip_serializing_if = "is_false")]
        undo: bool,
        attempt: u32,
        /// `succeeded`, `refused`, `unknown` or `interrupted`.
        answer: String,
    },
    Ended(End),
    /// Another execution does it again from the beginning. It changes nothing.
    Restarted {
        id: String,
        by: Actor,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_by: Option<Actor>,
    },
    /// This version cannot read it, for this reason. It is never written.
    #[serde(skip)]
    #[cfg_attr(not(feature = "postgres"), allow(dead_code))]
    Unread(String),
}

/// What needs another person.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Deed {
    Settle {
        step: String,
        #[serde(default, skip_serializing_if = "is_false")]
        undo: bool,
        decision: Decision,
    },
    Close,
    /// Under this id.
    Restart {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Started {
    /// The fingerprint of the definition it starts with.
    pub(crate) plan: String,
    pub(crate) input: Json,
    /// Random. Idempotency keys come from it, so that an id that is used again
    /// after a purge does not repeat the keys of the first execution.
    pub(crate) key: String,
    /// The name of the key all values of this execution are encrypted with.
    /// Without it none of them is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sealed_by: Option<String>,
    pub(crate) caller: Caller,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) trace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent: Option<String>,
    /// The execution this one does again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) restarts: Option<String>,
}

/// What follows an attempt that did not succeed. It is decided with the
/// definition of that moment and followed ever after.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Then {
    Again {
        at: Time,
    },
    /// The step that is done instead.
    Instead,
    /// Waits for a person.
    Hold,
    /// Undoes everything, or the optional lane with this address.
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lane: Option<String>,
        #[serde(default, skip_serializing_if = "is_default")]
        cause: Cause,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Request {
    Cancel,
    Pause,
    Resume,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Decision {
    /// With the value of the step; without one for an undo.
    Happened {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Json>,
    },
    /// Nothing follows for an undo: the step stays as it is.
    DidNotHappen {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<Then>,
    },
    RunAgain {
        /// To the end, although the execution is to stop: a repeated
        /// transaction that is done in part cannot be undone.
        #[serde(default, skip_serializing_if = "is_false")]
        finish: bool,
    },
}

/// Why a step failed. Steps other than streams are only ever refused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cause {
    /// The step said no.
    #[default]
    Refused,
    /// The stream took longer than its time limit.
    Timeout,
    /// The next item of the stream took too long.
    Idle,
    /// The stream panicked, did not know what happened, or gave a result that
    /// cannot be written.
    Fault,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum End {
    Completed {
        value: Json,
    },
    Failed(Failed),
    Cancelled {
        by: Actor,
    },
    /// A person ended it. Effects may be left.
    Closed {
        by: Actor,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approved_by: Option<Actor>,
    },
}

/// The refusal that made a lane, or the whole execution, undo what it had done.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Failed {
    pub(crate) step: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) cause: Cause,
    pub(crate) reason: String,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Whether what is at `other` gets something from the step at `step`: it is that
/// step, or it comes after it. Lanes beside each other get nothing.
fn uses(step: &str, other: &str) -> bool {
    let pairs = step.split('/').zip(other.split('/'));
    // Nodes and lanes take turns in an address.
    let differs = pairs.enumerate().find(|(_, (step, other))| step != other);
    differs.is_none_or(|(place, _)| place % 2 == 0)
}

/// Where a person has given a step its value, if nothing has used that yet: then
/// they can give it another one.
pub(crate) fn first_given(records: &[impl Borrow<Record>], step: &str) -> Option<usize> {
    let mut first = None;
    for (index, record) in records.iter().enumerate().rev() {
        let record = record.borrow();
        match record {
            _ if record.given_to() == Some(step) => first = Some(index),
            Record::Adopted { .. } | Record::Ended(_) => break,
            Record::Late { .. } | Record::Signalled { .. } | Record::Proposed { .. } => {}
            _ if record.step().is_some_and(|other| uses(step, &other)) => break,
            _ => {}
        }
    }
    first
}

impl Record {
    /// The step that a person has given its value with this.
    pub(crate) fn given_to(&self) -> Option<&str> {
        match self {
            Self::Settled {
                step,
                undo: false,
                decision: Decision::Happened { .. },
                ..
            } => Some(step),
            _ => None,
        }
    }

    /// The address of the step it is about.
    pub(crate) fn step(&self) -> Option<String> {
        #[derive(Deserialize)]
        struct Body {
            step: Option<String>,
        }
        self.row().ok()?.body.read::<Body>().ok()?.step
    }

    /// Every value in it, with a name for what it is and the address it belongs
    /// to. An encrypted value opens only with the same name and address: a value
    /// that is missing here is written as it is.
    pub(crate) fn values(&mut self) -> Vec<(&'static str, String, &mut Json)> {
        fn decided(decision: &mut Decision) -> Option<&mut Json> {
            match decision {
                Decision::Happened { value } => value.as_mut(),
                _ => None,
            }
        }
        match self {
            Self::Started(started) => vec![("started", String::new(), &mut started.input)],
            Self::Succeeded { step, value } => vec![("succeeded", step.clone(), value)],
            Self::Signalled { step, value, .. } => vec![("signalled", step.clone(), value)],
            Self::Proposed {
                what: Deed::Settle { step, decision, .. },
                ..
            } => {
                let value = decided(decision).into_iter();
                value.map(|it| ("proposed", step.clone(), it)).collect()
            }
            Self::Settled { step, decision, .. } => {
                let value = decided(decision).into_iter();
                value.map(|it| ("settled", step.clone(), it)).collect()
            }
            Self::Adopted { with, .. } => {
                let input = with.input.iter_mut();
                let input = input.map(|input| ("adopted input", String::new(), input));
                let values = with.values.iter_mut();
                let values = values.map(|(step, value)| ("adopted", step.clone(), value));
                input.chain(values).collect()
            }
            Self::Ended(End::Completed { value }) => vec![("ended", String::new(), value)],
            _ => Vec::new(),
        }
    }
}

/// A record as the store keeps it: its kind and the rest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Row {
    pub(crate) kind: String,
    pub(crate) body: Json,
}

impl Record {
    pub(crate) fn row(&self) -> serde_json::Result<Row> {
        serde_json::from_str(&serde_json::to_string(self)?)
    }

    #[cfg(any(test, feature = "postgres"))]
    pub(crate) fn from_row(row: &Row) -> serde_json::Result<Self> {
        serde_json::from_str(&serde_json::to_string(row)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_013_what_uses_a_value() {
        let given = |step: &str| Record::Settled {
            step: step.into(),
            undo: false,
            decision: Decision::Happened { value: None },
            by: Actor::library("test"),
            reason: String::new(),
            approved_by: None,
        };
        let lost = |step: &str| Record::Interrupted { step: step.into() };
        let late = Record::Late {
            step: "b".into(),
            undo: false,
            attempt: 1,
            answer: "succeeded".into(),
        };
        let cancel = Record::Requested {
            what: Request::Cancel,
            by: Actor::library("test"),
        };
        // The value of the step in the lane `l/x`.
        for (step, is_used) in [
            ("l/x/a", true),
            ("l/x/b", true),
            ("l/x/m/0/c", true),
            ("l/y/b", false),
            ("l/xy/b", false),
            ("m", true),
            ("m/0/c", true),
        ] {
            let records = [given("a"), given("l/x/a"), lost(step)];
            assert_eq!(
                first_given(&records, "l/x/a"),
                (!is_used).then_some(1),
                "{step}"
            );
        }
        assert_eq!(first_given(&[given("l/x/a"), lost("m/0/b")], "l/x/a"), None);
        assert_eq!(first_given(&[given("a"), lost("l/x/b")], "a"), None);
        let between = [given("a"), late, cancel, given("a")];
        assert_eq!(first_given(&between, "a"), Some(0));
        assert_eq!(first_given(&between, "b"), None);
        let again = [given("a"), lost("a"), given("a")];
        assert_eq!(first_given(&again, "a"), Some(2));
        // Another version has read it.
        let adopted = Record::Adopted {
            plan: String::new(),
            with: Adoption::default(),
        };
        assert_eq!(first_given(&[given("a"), adopted], "a"), None);
    }

    #[test]
    fn jrn_001_a_record_is_a_kind_and_a_body() {
        let value = Json::of("\0").unwrap();
        let record = Record::Succeeded {
            step: "charge".into(),
            value,
        };
        let row = record.row().unwrap();
        assert_eq!(row.kind, "succeeded");
        assert_eq!(row.body.text(), r#"{"step":"charge","value":"\u0000"}"#);
        assert_eq!(Record::from_row(&row).unwrap(), record);
    }

    /// These texts are in journals. A test that has to change here is a change
    /// of the format.
    #[test]
    fn jrn_003_the_texts_of_the_format() {
        let by = Actor::library("deadline");
        let undo = Then::Undo {
            lane: Some("prepare/mail".into()),
            cause: Cause::Refused,
        };
        let cases = [
            (
                Record::Began {
                    step: "a".into(),
                    attempt: 1,
                    how: Kind::Once,
                    key: "k".into(),
                    until: None,
                    child: None,
                },
                r#"{"kind":"began","body":{"step":"a","attempt":1,"how":"once","key":"k"}}"#,
            ),
            (
                Record::Refused {
                    step: "a".into(),
                    reason: "no".into(),
                    then: undo,
                },
                r#"{"kind":"refused","body":{"step":"a","reason":"no","then":{"undo":{"lane":"prepare/mail"}}}}"#,
            ),
            (
                Record::Unknown {
                    step: "a".into(),
                    reason: "?".into(),
                    then: Then::Again { at: Time(5) },
                },
                r#"{"kind":"unknown","body":{"step":"a","reason":"?","then":{"again":{"at":5}}}}"#,
            ),
            (
                Record::Escaped {
                    step: "a".into(),
                    undo: false,
                    reason: "?".into(),
                },
                r#"{"kind":"escaped","body":{"step":"a","reason":"?"}}"#,
            ),
            (
                Record::Escaped {
                    step: "a".into(),
                    undo: true,
                    reason: "?".into(),
                },
                r#"{"kind":"escaped","body":{"step":"a","undo":true,"reason":"?"}}"#,
            ),
            (
                Record::Lost {
                    step: "a".into(),
                    runner: "r".into(),
                    then: Then::Hold,
                },
                r#"{"kind":"lost","body":{"step":"a","runner":"r","then":"hold"}}"#,
            ),
            (
                Record::Interrupted { step: "a".into() },
                r#"{"kind":"interrupted","body":{"step":"a"}}"#,
            ),
            (
                Record::Requested {
                    what: Request::Cancel,
                    by: by.clone(),
                },
                r#"{"kind":"requested","body":{"what":"cancel","by":{"subject":"ranvier:deadline"}}}"#,
            ),
            (
                Record::Settled {
                    step: "a".into(),
                    undo: true,
                    decision: Decision::DidNotHappen { then: None },
                    by: by.clone(),
                    reason: "seen".into(),
                    approved_by: None,
                },
                r#"{"kind":"settled","body":{"step":"a","undo":true,"decision":{"did_not_happen":{}},"by":{"subject":"ranvier:deadline"},"reason":"seen"}}"#,
            ),
            (
                Record::Proposed {
                    what: Deed::Settle {
                        step: "a".into(),
                        undo: true,
                        decision: Decision::DidNotHappen { then: None },
                    },
                    by: Actor::library("test"),
                    reason: "gone".into(),
                },
                r#"{"kind":"proposed","body":{"what":{"settle":{"step":"a","undo":true,"decision":{"did_not_happen":{}}}},"by":{"subject":"ranvier:test"},"reason":"gone"}}"#,
            ),
            (
                Record::Proposed {
                    what: Deed::Close,
                    by: by.clone(),
                    reason: "gone".into(),
                },
                r#"{"kind":"proposed","body":{"what":"close","by":{"subject":"ranvier:deadline"},"reason":"gone"}}"#,
            ),
            (
                Record::Proposed {
                    what: Deed::Restart { id: "e2".into() },
                    by: by.clone(),
                    reason: "gone".into(),
                },
                r#"{"kind":"proposed","body":{"what":{"restart":{"id":"e2"}},"by":{"subject":"ranvier:deadline"},"reason":"gone"}}"#,
            ),
            (
                Record::Rejected {
                    by: by.clone(),
                    reason: "no".into(),
                },
                r#"{"kind":"rejected","body":{"by":{"subject":"ranvier:deadline"},"reason":"no"}}"#,
            ),
            (
                Record::Restarted {
                    id: "e2".into(),
                    by: by.clone(),
                    approved_by: None,
                },
                r#"{"kind":"restarted","body":{"id":"e2","by":{"subject":"ranvier:deadline"}}}"#,
            ),
            (
                Record::Ended(End::Closed {
                    by: by.clone(),
                    reason: "gone".into(),
                    approved_by: Some(Actor::library("test")),
                }),
                r#"{"kind":"ended","body":{"closed":{"by":{"subject":"ranvier:deadline"},"reason":"gone","approved_by":{"subject":"ranvier:test"}}}}"#,
            ),
            (
                Record::Late {
                    step: "a".into(),
                    undo: false,
                    attempt: 2,
                    answer: "refused".into(),
                },
                r#"{"kind":"late","body":{"step":"a","attempt":2,"answer":"refused"}}"#,
            ),
            (
                Record::Refused {
                    step: "a".into(),
                    reason: "it took too long".into(),
                    then: Then::Undo {
                        lane: None,
                        cause: Cause::Timeout,
                    },
                },
                r#"{"kind":"refused","body":{"step":"a","reason":"it took too long","then":{"undo":{"cause":"timeout"}}}}"#,
            ),
            (
                Record::Ended(End::Cancelled { by }),
                r#"{"kind":"ended","body":{"cancelled":{"by":{"subject":"ranvier:deadline"}}}}"#,
            ),
            (
                Record::Ended(End::Failed(Failed {
                    step: "a".into(),
                    cause: Cause::Refused,
                    reason: "no".into(),
                })),
                r#"{"kind":"ended","body":{"failed":{"step":"a","reason":"no"}}}"#,
            ),
        ];
        for (record, text) in cases {
            assert_eq!(serde_json::to_string(&record).unwrap(), text);
            assert_eq!(serde_json::from_str::<Record>(text).unwrap(), record);
        }
    }
}
