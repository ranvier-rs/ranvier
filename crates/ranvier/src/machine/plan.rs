//! A definition as the state machine sees it: names and kinds, without code.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

/// A workflow, or a lane of one. Its JSON is what the store keeps and what the
/// fingerprint is made of. **What has its default value is not written**, so
/// that a definition keeps its fingerprint when the library learns something
/// new. To change what a default means is to change the format of the journal.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) version: Option<String>,
    pub(crate) nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Node {
    Step(Step),
    /// Lanes that run together.
    All(All),
    /// One lane for every item of the list before it.
    Each(Each),
    /// One of its arms, by the value before it.
    Choose(Choose),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct All {
    pub(crate) name: String,
    pub(crate) lanes: Vec<LanePlan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Each {
    pub(crate) name: String,
    pub(crate) lane: LanePlan,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choose {
    pub(crate) name: String,
    pub(crate) arms: Vec<Plan>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LanePlan {
    pub(crate) plan: Plan,
    /// A refusal undoes this lane only, and the execution goes on.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Step {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) undo: Option<UndoKind>,
    /// The step that is done instead if this one is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) instead: Option<Instead>,
    /// A final refusal waits for a person instead of undoing.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) hold_on_refusal: bool,
    /// The signal it waits for says who may answer.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) guarded: bool,
    /// The name of the workflow it waits for an execution of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) child: Option<String>,
    #[serde(skip)]
    pub(crate) policy: Policy,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Instead {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) kind: Kind,
    #[serde(skip)]
    pub(crate) policy: Policy,
}

/// What a step does, and so what it means if its answer is lost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    /// An effect outside that must not happen twice.
    #[default]
    Once,
    /// An effect outside that may happen again, even at the same time.
    Repeatable,
    /// SQL only, committed with the journal.
    Tx,
    /// The same, round after round.
    Rounds,
    /// Hands out items. There is at most one, and it is in no lane.
    Stream,
    /// Waits for a signal.
    Signal,
    /// Waits for a time.
    Sleep,
    /// Waits for another execution.
    Child,
}

impl Kind {
    /// Waits for something outside and has no effect of its own to lose.
    pub(crate) fn waits(self) -> bool {
        matches!(self, Self::Signal | Self::Sleep | Self::Child)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UndoKind {
    Once,
    Repeatable,
    Tx,
}

impl UndoKind {
    pub(crate) fn may_repeat(self) -> bool {
        self != Self::Once
    }
}

/// What may change without a new definition: it is not in the JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Policy {
    pub(crate) retry: Retry,
    /// Of one attempt; for a step that waits, how long it does.
    pub(crate) timeout: Duration,
    /// For a stream, the time to the next item.
    pub(crate) idle: Option<Duration>,
    /// For a stream, how many items may wait for the consumer.
    pub(crate) buffer: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            retry: Retry::attempts(1),
            timeout: Duration::from_secs(300),
            idle: None,
            buffer: 64,
        }
    }
}

/// How often a step is tried and how long to wait in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Retry {
    attempts: u32,
    first_delay: Duration,
    longest_delay: Duration,
}

impl Retry {
    /// At most this many attempts, the first one included, without a pause.
    ///
    /// # Panics
    ///
    /// If `count` is 0.
    pub fn attempts(count: u32) -> Self {
        assert!(count > 0, "a step is tried at least once");
        Self {
            attempts: count,
            first_delay: Duration::ZERO,
            longest_delay: Duration::ZERO,
        }
    }

    /// Waits this long before every further attempt.
    #[must_use]
    pub fn every(self, delay: Duration) -> Self {
        self.doubling(delay, delay)
    }

    /// Waits `first`, then twice as long every time, but never longer than
    /// `longest`.
    #[must_use]
    pub fn doubling(self, first: Duration, longest: Duration) -> Self {
        Self {
            first_delay: first,
            longest_delay: longest,
            ..self
        }
    }

    /// How long to wait after `failed` attempts, or nothing if that was the last.
    pub(crate) fn after(&self, failed: u32) -> Option<Duration> {
        if failed >= self.attempts {
            return None;
        }
        let doubled = 2u32.saturating_pow(failed.saturating_sub(1));
        Some(
            self.first_delay
                .saturating_mul(doubled)
                .min(self.longest_delay),
        )
    }
}

/// The version of a definition that says nothing about it.
pub(crate) const FIRST_VERSION: &str = "1";

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Plan {
    /// The hash of everything that decides whether an execution can go on with
    /// this definition.
    pub(crate) fn fingerprint(&self) -> String {
        let text = serde_json::to_vec(self).expect("a plan is plain JSON");
        hex(&Sha256::digest(text)[..16])
    }

    /// Its steps, those of the lanes too.
    pub(crate) fn steps(&self) -> Vec<&Step> {
        self.nodes.iter().flat_map(Node::steps).collect()
    }

    /// A definition that names none has version 1.
    pub(crate) fn version(&self) -> &str {
        self.version.as_deref().unwrap_or(FIRST_VERSION)
    }

    /// The step that hands out items.
    pub(crate) fn stream(&self) -> Option<usize> {
        let streams = |node: &Node| matches!(node, Node::Step(step) if step.kind == Kind::Stream);
        self.nodes.iter().position(streams)
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Node {
    pub(crate) fn steps(&self) -> Vec<&Step> {
        match self {
            Self::Step(step) => vec![step],
            Self::All(all) => {
                let lanes = all.lanes.iter();
                lanes.flat_map(|lane| lane.plan.steps()).collect()
            }
            Self::Each(each) => each.lane.plan.steps(),
            Self::Choose(choose) => choose.arms.iter().flat_map(Plan::steps).collect(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Step(step) => &step.name,
            Self::All(all) => &all.name,
            Self::Each(each) => &each.name,
            Self::Choose(choose) => &choose.name,
        }
    }
}

impl Step {
    /// Whether the step or its undo is a transaction of the store.
    pub(crate) fn needs_sql(&self) -> bool {
        matches!(self.kind, Kind::Tx | Kind::Rounds) || self.undo == Some(UndoKind::Tx)
    }

    pub(crate) fn policy(&self, instead: bool) -> &Policy {
        match &self.instead {
            Some(other) if instead => &other.policy,
            _ => &self.policy,
        }
    }

    pub(crate) fn kind(&self, instead: bool) -> Kind {
        match &self.instead {
            Some(other) if instead => other.kind,
            _ => self.kind,
        }
    }
}

/// The rule for the name of a workflow, a step, a lane, a signal or a
/// schedule. Names are joined to addresses and ids, so that a separator in a
/// name would give two steps one address.
pub(crate) fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        Err("is empty")
    } else if name.len() > 100 {
        Err("is longer than 100 bytes")
    } else if name.contains(['/', '*', '~', '@']) {
        Err("contains one of / * ~ @")
    } else if name.contains(|c: char| c.is_whitespace() || c.is_control()) {
        Err("contains a space or a control character")
    } else if name.bytes().all(|byte| byte.is_ascii_digit()) {
        Err("is a number, which is the name of a lane of a list")
    } else {
        Ok(())
    }
}

/// The rule for an id an application gives an execution.
pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && !id.starts_with('~')
        && !id.contains(|c: char| c == '/' || c.is_whitespace() || c.is_control() || is_unseen(c))
}

/// Nobody sees these: two ids would look the same, or like others.
fn is_unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str) -> Step {
        Step {
            name: name.into(),
            kind: Kind::Once,
            undo: None,
            instead: None,
            hold_on_refusal: false,
            guarded: false,
            child: None,
            policy: Policy::default(),
        }
    }

    fn plan(step: Step) -> Plan {
        Plan {
            name: "order".into(),
            version: None,
            nodes: vec![Node::Step(step)],
        }
    }

    #[test]
    fn def_001_names() {
        for good in ["charge", "결제", "a.b-c_d", "2nd", &"x".repeat(100)] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in [
            "",
            "a/b",
            "a*",
            "~a",
            "a@b",
            "a b",
            "a\u{a0}b",
            "a\n",
            "a\0",
            "12",
            &"x".repeat(101),
        ] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn def_002_ids() {
        for good in ["order-1", "1", "a~b", "주문@1*", &"x".repeat(255)] {
            assert!(is_id(good), "{good}");
        }
        for bad in [
            "",
            "~a",
            "a/b",
            "a b",
            "a\u{3000}b",
            "a\t",
            "a\u{202e}b",
            "a\u{200b}",
            &"x".repeat(256),
        ] {
            assert!(!is_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn def_003_a_default_is_not_written() {
        let plain = plan(step("charge"));
        let text = serde_json::to_string(&plain).unwrap();
        assert_eq!(
            text,
            r#"{"name":"order","nodes":[{"step":{"name":"charge"}}]}"#
        );
        // This value is in journals: it must never change.
        assert_eq!(plain.fingerprint(), "82ff13a3f97e25f3a27241e79da96b13");

        let mut other = step("charge");
        other.policy.retry = Retry::attempts(5);
        other.policy.timeout = Duration::from_secs(1);
        assert_eq!(plan(other).fingerprint(), plain.fingerprint());
    }

    #[test]
    fn def_007_what_needs_a_database() {
        for (kind, undo, needs) in [
            (Kind::Once, None, false),
            (Kind::Once, Some(UndoKind::Once), false),
            (Kind::Once, Some(UndoKind::Tx), true),
            (Kind::Tx, None, true),
            (Kind::Tx, Some(UndoKind::Tx), true),
            (Kind::Rounds, None, true),
        ] {
            let step = Step {
                kind,
                undo,
                ..step("a")
            };
            assert_eq!(step.needs_sql(), needs, "{step:?}");
        }
    }

    /// Definitions are in the store, and executions know theirs by this
    /// fingerprint. Neither may ever change.
    #[test]
    fn def_003_the_text_of_everything_a_definition_can_have() {
        let text = concat!(
            r#"{"name":"order","version":"2","nodes":["#,
            r#"{"step":{"name":"a","kind":"tx","undo":"tx"}},"#,
            r#"{"step":{"name":"b","kind":"repeatable","undo":"repeatable","instead":{"name":"c","kind":"tx"}}},"#,
            r#"{"step":{"name":"d","undo":"once","instead":{"name":"e"},"hold_on_refusal":true}},"#,
            r#"{"step":{"name":"f","kind":"rounds"}},"#,
            r#"{"step":{"name":"g","kind":"signal","guarded":true}},"#,
            r#"{"step":{"name":"h","kind":"sleep"}},"#,
            r#"{"step":{"name":"i","kind":"child","child":"ship"}},"#,
            r#"{"all":{"name":"j","lanes":[{"plan":{"name":"k","nodes":[]}},{"plan":{"name":"l","nodes":[]},"optional":true}]}},"#,
            r#"{"each":{"name":"m","lane":{"plan":{"name":"n","nodes":[]}}}},"#,
            r#"{"choose":{"name":"o","arms":[{"name":"p","nodes":[]}]}},"#,
            r#"{"step":{"name":"q","kind":"stream"}}]}"#,
        );
        let plan: Plan = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&plan).unwrap(), text);
        assert_eq!(plan.fingerprint(), "4cd08a1c16a2c85450d37bef81067230");
    }

    #[test]
    fn def_004_the_shape_makes_the_fingerprint() {
        let mut seen = std::collections::BTreeSet::new();
        assert!(seen.insert(plan(step("charge")).fingerprint()));
        assert!(seen.insert(plan(step("pay")).fingerprint()));
        assert!(
            seen.insert(
                plan(Step {
                    kind: Kind::Tx,
                    ..step("charge")
                })
                .fingerprint()
            )
        );
        assert!(
            seen.insert(
                plan(Step {
                    undo: Some(UndoKind::Once),
                    ..step("charge")
                })
                .fingerprint()
            )
        );
        assert!(
            seen.insert(
                plan(Step {
                    undo: Some(UndoKind::Tx),
                    ..step("charge")
                })
                .fingerprint()
            )
        );
        assert!(
            seen.insert(
                plan(Step {
                    hold_on_refusal: true,
                    ..step("charge")
                })
                .fingerprint()
            )
        );
        let instead = Instead {
            name: "invoice".into(),
            kind: Kind::Once,
            policy: Policy::default(),
        };
        assert!(
            seen.insert(
                plan(Step {
                    instead: Some(instead),
                    ..step("charge")
                })
                .fingerprint()
            )
        );
        let guarded = Step {
            guarded: true,
            ..step("charge")
        };
        assert!(seen.insert(plan(guarded).fingerprint()));
        for child in ["ship", "bill"] {
            let step = Step {
                child: Some(child.into()),
                ..step("charge")
            };
            assert!(seen.insert(plan(step).fingerprint()));
        }
        let version = Some("2".into());
        assert!(
            seen.insert(
                Plan {
                    version,
                    ..plan(step("charge"))
                }
                .fingerprint()
            )
        );
        for optional in [false, true] {
            let lane = LanePlan {
                plan: plan(step("charge")),
                optional,
            };
            let each = Node::Each(Each {
                name: "pack".into(),
                lane: lane.clone(),
            });
            let all = Node::All(All {
                name: "pack".into(),
                lanes: vec![lane],
            });
            for node in [each, all] {
                assert!(
                    seen.insert(
                        Plan {
                            nodes: vec![node],
                            ..plan(step("x"))
                        }
                        .fingerprint()
                    )
                );
            }
        }
        let choose = Node::Choose(Choose {
            name: "pack".into(),
            arms: vec![plan(step("charge"))],
        });
        assert!(
            seen.insert(
                Plan {
                    nodes: vec![choose],
                    ..plan(step("x"))
                }
                .fingerprint()
            )
        );
    }

    #[test]
    fn a_plan_is_read_back() {
        let plan = plan(Step {
            kind: Kind::Rounds,
            undo: Some(UndoKind::Repeatable),
            ..step("clean")
        });
        let text = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<Plan>(&text).unwrap(), plan);
    }

    #[test]
    fn pol_001_delays_double_up_to_the_longest() {
        let second = Duration::from_secs(1);
        let retry = Retry::attempts(6).doubling(second, 5 * second);
        let delays: Vec<_> = (1..=6).map(|failed| retry.after(failed)).collect();
        assert_eq!(
            delays,
            [
                Some(second),
                Some(2 * second),
                Some(4 * second),
                Some(5 * second),
                Some(5 * second),
                None
            ]
        );
        assert_eq!(Retry::attempts(2).every(second).after(1), Some(second));
        assert_eq!(Retry::attempts(1).after(1), None);
        assert_eq!(
            Retry::attempts(u32::MAX)
                .doubling(second, second * 60)
                .after(4_000_000_000),
            Some(second * 60)
        );
    }
}
