//! What people do with executions.

use crate::Result;
use ranvier::{Acted, Action, Client, Filter, Phase, Store};
use std::fmt::Write;

/// Everything that waits for an operator, one line for each.
pub(crate) async fn list<S: Store>(client: &Client<S>, workflow: Option<&str>) -> Result<String> {
    let mut filter = Filter {
        workflow: workflow.map(ToOwned::to_owned),
        state: Some(Phase::Held),
        ..Filter::default()
    };
    let mut text = String::new();
    loop {
        let page = client.list(&filter).await?;
        for it in page.executions {
            let step = it.step.unwrap_or_default();
            let reason = it.reason.unwrap_or_default();
            writeln!(text, "{} {}: {step}: {reason}", it.workflow, it.id)?;
        }
        match page.next {
            Some(next) => filter.after = next,
            None => return Ok(text),
        }
    }
}

/// How one execution stands, what has happened to it, and what can be done.
pub(crate) async fn show<S: Store>(client: &Client<S>, id: &str) -> Result<String> {
    let seen = client.explain(id).await?;
    let mut text = format!("{id} is {}\n", seen.summary.state);
    if let Some(why) = seen.unread {
        writeln!(text, "  its journal cannot be read here: {why}")?;
    }
    for step in seen.steps {
        writeln!(text, "  {}: {}", step.step, step.state)?;
    }
    writeln!(text, "so far")?;
    for event in client.history(id).await? {
        let by = event.by.map(|by| format!("by {}", by.subject));
        let words = [Some(event.what), event.detail, event.step, event.reason, by];
        let words: Vec<_> = words.into_iter().flatten().collect();
        writeln!(text, "  {}", words.join(", "))?;
    }
    writeln!(text, "possible")?;
    for offer in seen.offers {
        let step = offer.step.unwrap_or_default();
        write!(text, "  {} {step}", offer.action)?;
        if let Some(leads_to) = offer.leads_to {
            write!(text, ", then it is {}", leads_to.state)?;
            if !leads_to.undoes.is_empty() {
                write!(text, " and this is undone: {}", leads_to.undoes.join(", "))?;
            }
        }
        if let Some(key) = offer.idempotency_key {
            write!(text, " (ask about the key {key})")?;
        }
        writeln!(text)?;
    }
    if let Some(proposal) = seen.proposal {
        let action = serde_json::to_string(&proposal.action)?;
        let by = proposal.by.subject;
        writeln!(text, "{by} proposes {action}: {}", proposal.reason)?;
    }
    Ok(text)
}

/// A page would send the revision that it has shown. Here it is the one of this
/// moment.
pub(crate) async fn act<S: Store>(
    client: &Client<S>,
    id: &str,
    action: &str,
    reason: &str,
) -> Result<String> {
    let action: Action = serde_json::from_str(action)?;
    let revision = client.explain(id).await?.summary.revision;
    Ok(match client.act(id, revision, action, reason).await? {
        Acted::Proposed { .. } => "somebody else has to approve it",
        _ => "done",
    }
    .to_owned())
}
