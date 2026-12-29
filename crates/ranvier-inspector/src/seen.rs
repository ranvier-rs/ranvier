//! What the API says. These types are its version 1: they do not change with those of the
//! library.

use crate::audit::{Proof, Written};
use jiff::Timestamp;
use ranvier::{Action, Decision};
use ranvier_http::{Contract, Json, Reply, Response};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A time in UTC (RFC 3339).
#[derive(Serialize, JsonSchema)]
#[schemars(inline, extend("format" = "date-time"))]
pub(crate) struct Time(String);

impl From<i64> for Time {
    fn from(milliseconds: i64) -> Self {
        let time = Timestamp::from_millisecond(milliseconds);
        Self(time.unwrap_or(Timestamp::UNIX_EPOCH).to_string())
    }
}

/// What this server is, and who it takes you for.
#[derive(Serialize, JsonSchema)]
pub(crate) struct About {
    pub(crate) name: &'static str,
    /// The version of the server.
    pub(crate) version: &'static str,
    /// The versions of the API it has.
    pub(crate) apis: Vec<&'static str>,
    pub(crate) you: You,
}

/// Who asks, as the server knows it from the credential.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "Caller")]
pub(crate) struct You {
    pub(crate) subject: String,
    /// The credential that acts for them.
    pub(crate) via: Option<String>,
    /// Whether it is an automated tool, which can only propose.
    pub(crate) agent: bool,
    /// The only tenant whose executions there are for them. Nothing: all of them.
    pub(crate) tenant: Option<String>,
    pub(crate) roles: Vec<String>,
    /// Whether they can approve what somebody else has proposed. Who has a credential acting
    /// for them cannot, unless it says so.
    pub(crate) may_approve: bool,
}

/// Who did something. The library itself has names that start with `ranvier:`.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Actor {
    pub(crate) subject: String,
    /// The credential that acted for them.
    pub(crate) via: Option<String>,
    /// Whether it is an automated tool.
    pub(crate) agent: bool,
}

impl From<ranvier::Actor> for Actor {
    fn from(actor: ranvier::Actor) -> Self {
        Self {
            subject: actor.subject,
            via: actor.via,
            agent: actor.agent,
        }
    }
}

/// How an execution stands.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    /// There is something to do, and nobody does it yet.
    Ready,
    /// A runner works on it.
    Running,
    /// It waits for the next attempt, a time, a signal or another execution.
    Waiting,
    /// Somebody has paused it.
    Paused,
    /// A person has to decide.
    Held,
    /// Every step succeeded.
    Completed,
    /// A step was refused, and everything before it is undone.
    Failed,
    /// It was cancelled, and everything is undone.
    Cancelled,
    /// A person ended it as it was.
    Closed,
}

impl From<Phase> for ranvier::Phase {
    fn from(phase: Phase) -> Self {
        match phase {
            Phase::Ready => Self::Ready,
            Phase::Running => Self::Running,
            Phase::Waiting => Self::Waiting,
            Phase::Paused => Self::Paused,
            Phase::Held => Self::Held,
            Phase::Completed => Self::Completed,
            Phase::Failed => Self::Failed,
            Phase::Cancelled => Self::Cancelled,
            Phase::Closed => Self::Closed,
        }
    }
}

/// Which executions to list. All that is said has to be true of them.
#[derive(Deserialize, JsonSchema)]
pub(crate) struct Sought {
    /// The name of their workflow.
    pub(crate) workflow: Option<String>,
    pub(crate) state: Option<Phase>,
    /// Their tenant. Whoever has a tenant sees no others anyway.
    pub(crate) tenant: Option<String>,
    /// The execution that has a step that waits for them.
    pub(crate) parent: Option<String>,
    /// Only those that have not ended.
    #[serde(default)]
    pub(crate) unfinished: bool,
    /// Nothing was written to them for so many seconds.
    pub(crate) unchanged_for: Option<u64>,
}

/// An execution in a few words.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Execution {
    id: String,
    workflow: String,
    #[schemars(with = "Phase")]
    state: ranvier::Phase,
    /// The address of the step this is about.
    step: Option<String>,
    /// Why it does not go on.
    reason: Option<String>,
    /// Who started it.
    caller: Actor,
    tenant: Option<String>,
    /// The execution that has a step that waits for it.
    parent: Option<String>,
    /// How often it was written. An action names the revision it is about.
    revision: u64,
    started_at: Time,
    /// When it was last written.
    updated_at: Time,
    ended_at: Option<Time>,
}

impl From<ranvier::Summary> for Execution {
    fn from(it: ranvier::Summary) -> Self {
        Self {
            id: it.id,
            workflow: it.workflow,
            state: it.state,
            step: it.step,
            reason: it.reason,
            caller: it.caller.into(),
            tenant: it.tenant,
            parent: it.parent,
            revision: it.revision,
            started_at: it.started_at.into(),
            updated_at: it.updated_at.into(),
            ended_at: it.ended_at.map(Time::from),
        }
    }
}

/// Where an execution stands, and what can be done about it.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Explanation {
    execution: Execution,
    /// Every step, those of the lanes that have begun too.
    steps: Vec<Step>,
    /// What a person can do now.
    offers: Vec<Offer>,
    /// The steps that wait for something else than a person.
    awaited: Vec<Awaited>,
    /// What waits for the approval of another person.
    proposal: Option<Proposal>,
    /// Why nobody can say more than the execution, if that is so.
    unread: Option<String>,
}

impl Explanation {
    pub(crate) fn of(it: ranvier::Explanation, is_operator: bool) -> Self {
        Self {
            execution: it.summary.into(),
            steps: it.steps.into_iter().map(Step::from).collect(),
            offers: it.offers.into_iter().map(Offer::from).collect(),
            awaited: it.awaited.into_iter().map(Awaited::from).collect(),
            proposal: it.proposal.map(|it| Proposal {
                hides_value: !is_operator && has_value(&it.action),
                action: Deed::of(it.action, is_operator),
                by: it.by.into(),
                reason: it.reason,
            }),
            unread: it.unread,
        }
    }
}

/// How far a step has come.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Step {
    /// The address of the step.
    step: String,
    #[schemars(with = "StepPhase")]
    state: &'static str,
    /// What the last attempt or a person said about it.
    reason: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "StepState")]
pub(crate) enum StepPhase {
    NotStarted,
    Running,
    /// For the next attempt, or for what it is about.
    Waiting,
    Completed,
    Refused,
    /// It may have happened.
    Unknown,
    /// Some rounds of it are done.
    Partial,
    Undoing,
    Undone,
    UndoFailed,
    /// A person decided to leave it as it is.
    Left,
}

impl From<ranvier::StepState> for Step {
    fn from(it: ranvier::StepState) -> Self {
        Self {
            step: it.step,
            state: it.state,
            reason: it.reason,
        }
    }
}

/// An action that is possible.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Offer {
    /// The `kind` of the action.
    #[schemars(with = "Offered")]
    action: &'static str,
    /// The address of the step, or nothing if it is about the execution.
    step: Option<String>,
    /// Why somebody may want this.
    reason: Option<String>,
    /// Whether it is about the undo of the step.
    undo: bool,
    /// The key the step or the undo has given to whoever takes its effect: ask them with
    /// it what happened.
    idempotency_key: Option<String>,
    /// Whether another person has to approve it.
    needs_approval: bool,
    /// What follows from it. It is left out if there are many steps to decide on.
    leads_to: Option<Prospect>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "OfferKind")]
pub(crate) enum Offered {
    Happened,
    DidNotHappen,
    RunAgain,
    Close,
    Restart,
}

impl From<ranvier::Offer> for Offer {
    fn from(it: ranvier::Offer) -> Self {
        Self {
            action: it.action,
            step: it.step,
            reason: it.reason,
            undo: it.undo,
            idempotency_key: it.idempotency_key,
            needs_approval: it.needs_approval,
            leads_to: it.leads_to.map(|it| Prospect {
                state: it.state,
                step: it.step,
                undoes: it.undoes,
            }),
        }
    }
}

/// Where an execution comes to without doing another step.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Prospect {
    #[schemars(with = "Phase")]
    state: ranvier::Phase,
    /// The step this is about: the next one, if it goes on.
    step: Option<String>,
    /// The steps it undoes on the way, if every undo works.
    undoes: Vec<String>,
}

/// A step that waits for a signal, a time or another execution.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Awaited {
    /// The address of the step.
    step: String,
    #[schemars(with = "What")]
    what: &'static str,
    /// When it is over.
    until: Option<Time>,
    /// The id of the other execution.
    execution: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "AwaitedKind")]
pub(crate) enum What {
    Signal,
    Time,
    Execution,
}

impl From<ranvier::Awaited> for Awaited {
    fn from(it: ranvier::Awaited) -> Self {
        Self {
            step: it.step,
            what: it.what,
            until: it.until.map(Time::from),
            execution: it.execution,
        }
    }
}

/// An action that waits for the approval of another person.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Proposal {
    action: Deed,
    by: Actor,
    /// Why.
    reason: String,
    /// The action has a value that only an operator sees.
    hides_value: bool,
}

/// What a person does about an execution.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "Action")]
pub(crate) enum Deed {
    /// The step happened, or its undo did.
    Happened {
        /// The address of the step.
        step: String,
        /// What it answered. An undo has nothing.
        #[serde(default)]
        value: Value,
    },
    /// It did not happen. For a step that is a refusal. For an undo it means that the step
    /// is left as it is.
    DidNotHappen {
        /// The address of the step.
        step: String,
    },
    /// The step or its undo is to be done again.
    RunAgain {
        /// The address of the step.
        step: String,
    },
    /// The execution ends as it is. Nothing is undone.
    Close {},
    /// Another one starts with the same input.
    Restart {
        /// The id of the new one.
        new_id: String,
    },
    /// Agrees with what was proposed.
    Approve {},
    /// Does not agree with it, or takes it back.
    Reject {},
}

fn has_value(action: &Action) -> bool {
    let Action::Settle { decision, .. } = action else {
        return false;
    };
    matches!(decision, Decision::Happened(value) if !value.is_null())
}

impl Deed {
    fn of(action: Action, is_operator: bool) -> Self {
        match action {
            Action::Settle { step, decision } => match decision {
                Decision::Happened(value) => Self::Happened {
                    step,
                    value: if is_operator { value } else { Value::Null },
                },
                Decision::DidNotHappen => Self::DidNotHappen { step },
                _ => Self::RunAgain { step },
            },
            Action::Restart { new_id } => Self::Restart { new_id },
            Action::Approve => Self::Approve {},
            Action::Reject => Self::Reject {},
            _ => Self::Close {},
        }
    }
}

impl From<Deed> for Action {
    fn from(deed: Deed) -> Self {
        let settle = |step, decision| Self::Settle { step, decision };
        match deed {
            Deed::Happened { step, value } => settle(step, Decision::Happened(value)),
            Deed::DidNotHappen { step } => settle(step, Decision::DidNotHappen),
            Deed::RunAgain { step } => settle(step, Decision::RunAgain),
            Deed::Close {} => Self::Close,
            Deed::Restart { new_id } => Self::Restart { new_id },
            Deed::Approve {} => Self::Approve,
            Deed::Reject {} => Self::Reject,
        }
    }
}

/// What somebody decides about an execution.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Decision")]
pub(crate) struct Decided {
    /// The revision they looked at. If the execution has changed since, nothing happens.
    pub(crate) revision: u64,
    pub(crate) action: Deed,
    /// Why, for whoever reads the journal later. Only `approve` and `reject` can do
    /// without.
    #[serde(default)]
    pub(crate) reason: String,
}

/// What became of an action.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Acted {
    pub(crate) outcome: Became,
    /// The revision that the execution has with it.
    pub(crate) revision: u64,
}

/// For the audit log it is said again beside the body.
impl Reply for Acted {
    fn describe(contract: &mut Contract) {
        Json::<Self>::describe(contract);
    }

    fn into_response(self) -> Response {
        let outcome = self.outcome;
        let mut response = Json(self).into_response();
        response.extensions_mut().insert(outcome);
        response
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(rename = "Outcome")]
pub(crate) enum Became {
    /// It is done.
    Applied,
    /// Another person has to approve this revision.
    Proposed,
}

/// Something that was written to a journal. It has no values.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Event {
    at: Time,
    /// Such as `began`, `succeeded`, `settled` or `ended`.
    what: String,
    /// What was requested, decided or proposed, how it ended, or the runner that was lost.
    detail: Option<String>,
    /// The address of the step.
    step: Option<String>,
    /// Which attempt it was.
    attempt: Option<u32>,
    /// Whether it is about the undo of the step.
    undo: bool,
    /// What the step or the person said.
    reason: Option<String>,
    by: Option<Actor>,
    approved_by: Option<Actor>,
    /// Another execution that has to do with it.
    execution: Option<String>,
}

impl From<ranvier::Event> for Event {
    fn from(it: ranvier::Event) -> Self {
        Self {
            at: it.at.into(),
            what: it.what,
            detail: it.detail,
            step: it.step,
            attempt: it.attempt,
            undo: it.undo,
            reason: it.reason,
            by: it.by.map(Actor::from),
            approved_by: it.approved_by.map(Actor::from),
            execution: it.execution,
        }
    }
}

/// The definition of a workflow.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Definition {
    workflow: String,
    /// What the application calls this version of it.
    version: String,
    /// Another one if a step is another one.
    pub(crate) fingerprint: String,
    /// Its steps, to draw or compare them.
    plan: Value,
}

impl From<ranvier::Definition> for Definition {
    fn from(it: ranvier::Definition) -> Self {
        Self {
            workflow: it.workflow,
            version: it.version,
            fingerprint: it.fingerprint,
            plan: it.plan,
        }
    }
}

/// A runner that has given a sign of life within the last 30 seconds.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Runner {
    /// The host it runs on and the number of its process. Empty for who has a tenant.
    name: String,
    seen_at: Time,
    workflows: Vec<Known>,
}

/// A workflow that a runner has. `/v1/plans` has its steps.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "RunnerWorkflow")]
pub(crate) struct Known {
    workflow: String,
    version: String,
    fingerprint: String,
}

impl From<ranvier::Alive> for Runner {
    fn from(it: ranvier::Alive) -> Self {
        let workflows = it.definitions.into_iter().map(|it| Known {
            workflow: it.workflow,
            version: it.version,
            fingerprint: it.fingerprint,
        });
        Self {
            name: it.name,
            seen_at: it.seen_at.into(),
            workflows: workflows.collect(),
        }
    }
}

/// What the store takes, for all processes at once.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    /// Everything.
    Open,
    /// No new executions. Those that are there go on to their end.
    Draining,
    /// No new executions, and no step of the others begins.
    Stopped,
}

impl From<Mode> for ranvier::Mode {
    fn from(mode: Mode) -> Self {
        match mode {
            Mode::Open => Self::Open,
            Mode::Draining => Self::Draining,
            Mode::Stopped => Self::Stopped,
        }
    }
}

/// The store that the executions are in.
#[derive(Serialize, JsonSchema)]
#[schemars(rename = "StoreState")]
pub(crate) struct Stored {
    #[schemars(with = "Mode")]
    pub(crate) mode: ranvier::Mode,
    /// Who set it. This and the next two are empty if nobody did, or for who has a tenant.
    pub(crate) by: Option<Actor>,
    pub(crate) reason: Option<String>,
    pub(crate) at: Option<Time>,
    /// Whether it takes only executions that are encrypted.
    pub(crate) requires_encryption: bool,
    /// Whether every execution has ended, as far as you see them.
    pub(crate) is_done: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewMode {
    pub(crate) mode: Mode,
    pub(crate) reason: String,
}

/// Why something is held.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Hold")]
pub(crate) struct Why {
    pub(crate) reason: String,
}

/// Something that starts executions at certain times.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Schedule {
    name: String,
    workflow: String,
    tenant: Option<String>,
    /// The times, as a cron expression.
    cron: String,
    /// The time zone these are in.
    zone: String,
    /// The next time. If that has passed, no runner was able to start it yet.
    next: Option<Time>,
    /// The execution that was started last.
    last: Option<String>,
    /// Whether that one has not ended yet.
    is_running: bool,
    /// How often nothing was started because the one before had not ended.
    skipped: u64,
    /// Whether a living runner has it. Without one nothing is started.
    has_runner: bool,
    is_held: bool,
    /// Who has held it or let it go.
    by: Option<Actor>,
    /// Why it is held.
    reason: Option<String>,
}

impl From<ranvier::Scheduled> for Schedule {
    fn from(it: ranvier::Scheduled) -> Self {
        Self {
            name: it.name,
            workflow: it.workflow,
            tenant: it.tenant,
            cron: it.cron,
            zone: it.zone,
            next: it.next.map(Time::from),
            last: it.last,
            is_running: it.is_running,
            skipped: it.skipped,
            has_runner: it.has_runner,
            is_held: it.is_held,
            by: it.by.map(Actor::from),
            reason: it.reason,
        }
    }
}

/// Which entries of the audit log to list. All that is said has to be true of them.
#[derive(Deserialize, JsonSchema)]
pub(crate) struct AuditSought {
    /// What they are about, such as `executions/refund-1`.
    pub(crate) target: Option<String>,
    /// Who did it.
    pub(crate) subject: Option<String>,
    /// Their tenant. Whoever has a tenant sees no others anyway.
    pub(crate) tenant: Option<String>,
    /// What was done, such as `inspector.cancel`.
    pub(crate) what: Option<String>,
    /// The request they belong to.
    pub(crate) request: Option<String>,
}

/// Something that somebody did, or wanted to do.
#[derive(Serialize, JsonSchema)]
pub(crate) struct AuditEntry {
    /// Its number. A later one has a larger one.
    id: i64,
    at: Time,
    what: String,
    target: Option<String>,
    by: Actor,
    tenant: Option<String>,
    /// Why, in their words.
    reason: Option<String>,
    /// What came of it. Nothing: this was written before it was done, or nobody has said.
    outcome: Option<String>,
    /// The request it belongs to.
    request: Option<String>,
    /// Anything else. What it is depends on what was done.
    detail: Value,
    /// Whether a change of it would be found.
    is_sealed: bool,
}

impl From<Written> for AuditEntry {
    fn from(it: Written) -> Self {
        Self {
            id: it.id,
            at: Time::from(it.at / 1000),
            what: it.what,
            target: it.target,
            by: Actor {
                subject: it.subject,
                via: it.via,
                agent: it.agent,
            },
            tenant: it.tenant,
            reason: it.reason,
            outcome: it.outcome,
            request: it.request,
            detail: it.detail,
            is_sealed: it.is_sealed,
        }
    }
}

/// Whether the entries of the audit log are as they were when they were sealed.
#[derive(Serialize, JsonSchema)]
pub(crate) struct AuditCheck {
    /// How many entries were looked at and are as they were.
    entries: i64,
    /// Up to this seal the entries are in files, and were not looked at.
    archived_to: Option<i64>,
    /// How many are not sealed yet.
    open: i64,
    /// When the oldest of those was written. If that is long ago, nothing seals.
    open_since: Option<Time>,
    /// What is not as it was. Nothing if all is well.
    broken: Vec<String>,
}

impl From<Proof> for AuditCheck {
    fn from(it: Proof) -> Self {
        Self {
            entries: it.entries,
            archived_to: it.archived_to,
            open: it.open,
            open_since: it.open_since.map(|since| Time::from(since / 1000)),
            broken: it.broken,
        }
    }
}

/// The executions that have not ended, and the runners of this process.
#[derive(Default, Serialize, JsonSchema)]
pub(crate) struct Check {
    /// How many can go on.
    pub(crate) fit: usize,
    /// Those that cannot.
    pub(crate) unfit: Vec<Unfit>,
}

/// An execution that the definition of this process does not fit.
#[derive(Serialize, JsonSchema)]
pub(crate) struct Unfit {
    execution: String,
    workflow: String,
    /// The address of the step that does not fit.
    step: Option<String>,
    /// What does not fit.
    reason: String,
}

impl From<ranvier::Unfit> for Unfit {
    fn from(it: ranvier::Unfit) -> Self {
        Self {
            execution: it.execution,
            workflow: it.workflow,
            step: it.step,
            reason: it.reason,
        }
    }
}
