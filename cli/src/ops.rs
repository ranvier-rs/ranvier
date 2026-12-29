//! `ranvier ops`: what the operations API can do, a command for each.

use crate::inspector::{Access, Ask, Inspector, Trouble};
use crate::{Answer, Said, mcp, tell};
use clap::{Args, Subcommand};
use reqwest::Method;
use serde_json::{Value, json};
use std::time::Duration;

/// Sees and decides what becomes of executions, over the operations API of a service
#[derive(Args, Debug)]
pub(crate) struct Ops {
    #[command(flatten)]
    access: Access,
    /// Gives the answer as the server gave it, for a program
    #[arg(long, global = true)]
    pub(crate) json: bool,
    #[command(subcommand)]
    what: What,
}

#[derive(Debug, Subcommand)]
enum What {
    /// Who you are for the server
    Whoami,
    /// The executions, by their ids
    List(List),
    /// Where an execution stands, and what you can do about it
    Show { id: String },
    /// What has happened to an execution
    History {
        id: String,
        #[command(flatten)]
        page: Page,
    },
    /// The steps an execution goes through
    Definition { id: String },

    /// Decides that a step has happened, or its undo
    Happened {
        #[command(flatten)]
        about: Step,
        /// What the step answered, as JSON. An undo has nothing
        #[arg(long, value_name = "JSON", value_parser = json_value)]
        value: Option<Value>,
    },
    /// Decides that a step has not happened. For an undo: that it stays as it is
    DidNotHappen(Step),
    /// Does a step again, or its undo
    RunAgain(Step),
    /// Ends an execution as it is. Nothing is undone
    Close(One),
    /// Starts another execution with the same input
    Restart {
        id: String,
        /// The id of the new one
        new_id: String,
        #[command(flatten)]
        why: Why,
    },
    /// Agrees with what another person has proposed
    Approve(Reply),
    /// Does not agree with it, or takes back what you have proposed
    Reject(Reply),
    /// Undoes an execution
    Cancel { id: String },
    /// Begins no more steps of an execution
    Pause { id: String },
    /// Goes on after a pause
    Resume { id: String },

    /// What the store takes
    Store,
    /// Sets what the store takes
    Mode {
        #[arg(value_parser = ["open", "draining", "stopped"])]
        mode: String,
        #[arg(long)]
        reason: String,
    },
    /// What starts by itself
    Schedules,
    /// Starts no more of a schedule
    HoldSchedule {
        name: String,
        #[arg(long)]
        reason: String,
    },
    /// Starts it again
    ReleaseSchedule { name: String },
    /// Forgets a schedule that no runner has
    DeleteSchedule { name: String },
    /// Who does the work
    Runners,
    /// The definitions that the runners have
    Plans,
    /// Which executions the server cannot go on with. It ends with 1 if there is one
    Check,
    /// What people did, the last first
    Audit(Audit),
    /// Whether the audit log is as it was written. It ends with 1 if not
    AuditCheck,

    /// Serves an automated tool over MCP (stdio). It can look and propose
    Mcp,
}

#[derive(Args, Debug)]
struct Page {
    /// Goes on after this, which the page before has named
    #[arg(long)]
    after: Option<String>,
    /// How many at most, up to 500
    #[arg(long)]
    limit: Option<u32>,
}

#[derive(Args, Debug)]
struct List {
    #[arg(long)]
    workflow: Option<String>,
    /// Such as held, waiting or failed
    #[arg(long)]
    state: Option<String>,
    #[arg(long)]
    tenant: Option<String>,
    /// The execution that has a step which waits for them
    #[arg(long)]
    parent: Option<String>,
    /// Only those that have not ended
    #[arg(long)]
    unfinished: bool,
    /// Nothing was written to them for so long, such as 90s, 10m, 2h or 3d
    #[arg(long, value_name = "TIME", value_parser = duration)]
    unchanged_for: Option<Duration>,
    #[command(flatten)]
    page: Page,
}

#[derive(Args, Debug)]
struct Audit {
    /// What it is about, such as executions/refund-1
    #[arg(long)]
    target: Option<String>,
    /// Who did it
    #[arg(long)]
    subject: Option<String>,
    #[arg(long)]
    tenant: Option<String>,
    /// Such as inspector.cancel
    #[arg(long)]
    what: Option<String>,
    #[arg(long)]
    request: Option<String>,
    #[command(flatten)]
    page: Page,
}

/// The execution as you have seen it, and why.
#[derive(Args, Debug)]
struct Why {
    /// The revision you have looked at. If it has changed since, nothing happens
    #[arg(long)]
    revision: u64,
    /// Why, for whoever reads the journal later
    #[arg(long)]
    reason: String,
}

#[derive(Args, Debug)]
struct One {
    id: String,
    #[command(flatten)]
    why: Why,
}

#[derive(Args, Debug)]
struct Step {
    id: String,
    /// The address of the step, as `show` has it
    step: String,
    #[command(flatten)]
    why: Why,
}

#[derive(Args, Debug)]
struct Reply {
    id: String,
    /// The revision you have looked at
    #[arg(long)]
    revision: u64,
    #[arg(long, default_value = "")]
    reason: String,
}

fn json_value(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|error| {
        format!("it is no JSON ({error}); a text needs its own quotes: '\"paid\"'")
    })
}

fn duration(text: &str) -> Result<Duration, String> {
    let wrong = || "say it like 90s, 10m, 2h or 3d".to_owned();
    let seconds = match text.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 60 * 60,
        Some('d') => 24 * 60 * 60,
        _ => return Err(wrong()),
    };
    let count: u64 = text[..text.len() - 1].parse().map_err(|_| wrong())?;
    let all = count.checked_mul(seconds).ok_or_else(wrong)?;
    Ok(Duration::from_secs(all))
}

/// The answer of the server, for people.
type Tell = Box<dyn FnOnce(&[u8]) -> Answer>;

fn plain(tell: impl FnOnce(&[u8]) -> Result<String, Trouble> + 'static) -> Tell {
    Box::new(move |answer| tell(answer).map(Said::yes))
}

/// For what has no answer.
fn done(text: impl Into<String>) -> Tell {
    let text = text.into();
    Box::new(move |_| Ok(Said::yes(text)))
}

impl Page {
    fn of(self, ask: Ask) -> Ask {
        ask.with("after", self.after).with("limit", self.limit)
    }
}

/// Decides about an execution.
pub(crate) fn act(id: &str, revision: u64, action: Value, reason: &str) -> Ask {
    let body = json!({ "revision": revision, "action": action, "reason": reason });
    Ask::new(Method::POST, &["executions", id, "actions"]).body(body)
}

impl What {
    /// What to ask the server for, and how to tell the answer. The other two do not ask once.
    fn ask(self) -> Option<(Ask, Tell)> {
        let decide = |id: String, why: Why, action: Value| {
            let ask = act(&id, why.revision, action, &why.reason);
            (ask, plain(move |answer| tell::acted(&id, answer)))
        };
        let settle = |about: Step, kind: &str| {
            let action = json!({ "kind": kind, "step": about.step });
            decide(about.id, about.why, action)
        };
        let reply = |it: Reply, kind: &str| {
            let (revision, reason) = (it.revision, it.reason);
            decide(it.id, Why { revision, reason }, json!({ "kind": kind }))
        };
        let request = |id: String, what: &str| {
            let ask = Ask::new(Method::POST, &["executions", &id, what]);
            let told = format!(
                "It is written down. This says what comes of it:\n  {}\n",
                tell::command("show", &[&id], "")
            );
            (ask, done(told))
        };
        Some(match self {
            Self::Whoami | Self::Mcp => return None,
            Self::List(it) => {
                let seconds = it.unchanged_for.map(|time| time.as_secs());
                let ask = Ask::get(&["executions"])
                    .with("workflow", it.workflow)
                    .with("state", it.state)
                    .with("tenant", it.tenant)
                    .with("parent", it.parent)
                    .with("unfinished", it.unfinished.then_some(true))
                    .with("unchanged_for", seconds);
                (it.page.of(ask), plain(tell::executions))
            }
            Self::Show { id } => (Ask::get(&["executions", &id]), plain(tell::explanation)),
            Self::History { id, page } => {
                let ask = Ask::get(&["executions", &id, "history"]);
                (page.of(ask), plain(tell::events))
            }
            Self::Definition { id } => {
                let ask = Ask::get(&["executions", &id, "definition"]);
                (ask, plain(tell::definition))
            }
            Self::Happened { about, value } => {
                let action = json!({ "kind": "happened", "step": about.step, "value": value });
                decide(about.id, about.why, action)
            }
            Self::DidNotHappen(about) => settle(about, "did_not_happen"),
            Self::RunAgain(about) => settle(about, "run_again"),
            Self::Close(One { id, why }) => decide(id, why, json!({ "kind": "close" })),
            Self::Restart { id, new_id, why } => {
                decide(id, why, json!({ "kind": "restart", "new_id": new_id }))
            }
            Self::Approve(it) => reply(it, "approve"),
            Self::Reject(it) => reply(it, "reject"),
            Self::Cancel { id } => request(id, "cancel"),
            Self::Pause { id } => request(id, "pause"),
            Self::Resume { id } => request(id, "resume"),
            Self::Store => (Ask::get(&["store"]), plain(tell::store)),
            Self::Mode { mode, reason } => {
                let told = format!("The store is {mode}\n");
                let ask = Ask::new(Method::PUT, &["store", "mode"]);
                (
                    ask.body(json!({ "mode": mode, "reason": reason })),
                    done(told),
                )
            }
            Self::Schedules => (Ask::get(&["schedules"]), plain(tell::schedules)),
            Self::HoldSchedule { name, reason } => {
                let ask = Ask::new(Method::POST, &["schedules", &name, "hold"]);
                (
                    ask.body(json!({ "reason": reason })),
                    done(format!("{name} is held\n")),
                )
            }
            Self::ReleaseSchedule { name } => {
                let ask = Ask::new(Method::POST, &["schedules", &name, "release"]);
                (ask, done(format!("{name} starts again\n")))
            }
            Self::DeleteSchedule { name } => {
                let ask = Ask::new(Method::DELETE, &["schedules", &name]);
                (ask, done(format!("{name} is forgotten\n")))
            }
            Self::Runners => (Ask::get(&["runners"]), plain(tell::runners)),
            Self::Plans => (Ask::get(&["plans"]), plain(tell::definitions)),
            Self::Check => (Ask::get(&["check"]).slow(), Box::new(tell::check)),
            Self::Audit(it) => {
                let ask = Ask::get(&["audit"])
                    .with("target", it.target)
                    .with("subject", it.subject)
                    .with("tenant", it.tenant)
                    .with("what", it.what)
                    .with("request", it.request);
                (it.page.of(ask), plain(tell::audit))
            }
            Self::AuditCheck => {
                let ask = Ask::get(&["audit", "check"]).slow();
                (ask, Box::new(tell::audit_check))
            }
        })
    }
}

impl Ops {
    pub(crate) fn run(self) -> Answer {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Trouble::Unreachable(error.to_string()))?;
        let answer = runtime.block_on(self.answer());
        // Whoever has started this for MCP may keep the input open.
        runtime.shutdown_background();
        answer
    }

    async fn answer(self) -> Answer {
        let inspector = Inspector::connect(&self.access).await?;
        if let What::Mcp = self.what {
            return mcp::serve(inspector).await;
        }
        let Some((ask, tell)) = self.what.ask() else {
            let about = &inspector.about;
            return Ok(Said::yes(if self.json {
                format!("{}\n", inspector.greeting)
            } else {
                tell::about(about)
            }));
        };
        let answer = inspector.ask(&ask).await?;
        let mut said = tell(&answer)?;
        if self.json {
            said.text = String::from_utf8_lossy(&answer).into_owned();
            if !said.text.is_empty() {
                said.text.push('\n');
            }
        }
        Ok(said)
    }
}
