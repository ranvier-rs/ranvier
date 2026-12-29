//! The answers of the Inspector for people.

use crate::inspector::{Trouble, understand};
use crate::plans::Definition;
use crate::seen::{
    About, Acted, Actor, AuditCheck, AuditEntry, Awaited, Check, Event, Execution, Explanation,
    Offer, Page, Proposal, Runner, Schedule, Store, Text,
};
use crate::{Answer, Said};
use serde::de::DeserializeOwned;
use serde_json::Value;

type Told = Result<String, Trouble>;

/// Columns as wide as they have to be. The last one is not filled up.
fn table<const N: usize>(head: [&str; N], rows: Vec<[String; N]>) -> String {
    let rows: Vec<_> = std::iter::once(head.map(str::to_owned))
        .chain(rows)
        .collect();
    let width = |column: usize| rows.iter().map(|row| row[column].chars().count()).max();
    let widths: Vec<_> = (0..N)
        .map(|column| width(column).unwrap_or_default())
        .collect();
    let mut told = String::new();
    for row in rows {
        let cells = row.iter().zip(&widths);
        let line: String = cells
            .map(|(cell, width)| format!("{cell:width$}  "))
            .collect();
        told += line.trim_end();
        told.push('\n');
    }
    told
}

fn or_nothing(it: Option<impl ToString>) -> String {
    it.map_or(String::new(), |it| it.to_string())
}

/// A page, and how to go on.
fn page<T: DeserializeOwned, const N: usize>(
    answer: &[u8],
    head: [&str; N],
    row: impl Fn(T) -> [String; N],
) -> Told {
    let Page { items, next } = understand(answer)?;
    if items.is_empty() {
        return Ok("nothing\n".to_owned());
    }
    let mut told = table(head, items.into_iter().map(row).collect());
    if let Some(next) = next {
        told += &format!("There is more: --after {}\n", quote(next.as_str()));
    }
    Ok(told)
}

/// For a shell. Whoever has started an execution may have chosen its id.
pub(crate) fn quote(text: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_./:,@%+".contains(c);
    if !text.is_empty() && text.chars().all(is_plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// A command that can be pasted.
pub(crate) fn command(what: &str, about: &[&str], more: &str) -> String {
    let quoted: Vec<_> = about.iter().map(|text| quote(text)).collect();
    let quoted = quoted.join(" ");
    // One that begins with `-` would be an option.
    if about.iter().any(|text| text.starts_with('-')) {
        format!("ranvier ops {what} {more} -- {quoted}")
    } else {
        format!("ranvier ops {what} {quoted} {more}")
    }
    .trim_end()
    .to_owned()
}

pub(crate) fn about(about: &About) -> String {
    let you = &about.you;
    let kind = if you.agent { ", an automated tool" } else { "" };
    let tenant = match &you.tenant {
        Some(tenant) => format!("the tenant {tenant}"),
        None => "all tenants".to_owned(),
    };
    let roles: Vec<_> = you.roles.iter().map(Text::as_str).collect();
    let roles = if roles.is_empty() {
        "none".to_owned()
    } else {
        roles.join(", ")
    };
    format!(
        "you      {}{kind}\nsees     {tenant}\nroles    {roles}\nserver   {} {}\n",
        you.subject, about.name, about.version
    )
}

pub(crate) fn executions(answer: &[u8]) -> Told {
    let head = ["ID", "WORKFLOW", "STATE", "STEP", "CHANGED", "REASON"];
    page(answer, head, |it: Execution| {
        [
            it.id.to_string(),
            it.workflow.to_string(),
            it.state.to_string(),
            or_nothing(it.step),
            it.updated_at.to_string(),
            or_nothing(it.reason),
        ]
    })
}

pub(crate) fn explanation(answer: &[u8]) -> Told {
    let it: Explanation = understand(answer)?;
    let Execution {
        id,
        workflow,
        state,
        step,
        reason,
        caller,
        tenant,
        parent,
        revision,
        started_at,
        updated_at,
    } = &it.execution;
    let of = |what: &str, text: &Option<Text>| match text {
        Some(text) => format!("{what}{text}"),
        None => String::new(),
    };
    let mut told = format!("{id}: {workflow} is {state}{}\n", of(" at ", step));
    told += &of("", reason)
        .lines()
        .map(|line| format!("  {line}\n"))
        .collect::<String>();
    told += &format!(
        "  started {started_at} by {caller}{}{}, changed {updated_at}, revision {revision}\n",
        of(" for the tenant ", tenant),
        of(" for ", parent),
    );
    if let Some(why) = &it.unread {
        told += &format!("\nMore cannot be said: {why}\n");
    }
    if !it.steps.is_empty() {
        let row = |step: &crate::seen::Step| {
            let reason = or_nothing(step.reason.clone());
            [step.step.to_string(), step.state.to_string(), reason]
        };
        let rows = it.steps.iter().map(row).collect();
        told += &format!("\n{}", table(["STEP", "STATE", "REASON"], rows));
    }
    if !it.awaited.is_empty() {
        told.push('\n');
        told.extend(it.awaited.iter().map(awaited));
    }
    if let Some(proposal) = &it.proposal {
        told += &format!("\n{}", proposed(id, *revision, proposal));
    }
    if !it.offers.is_empty() {
        told += "\nWhat you can do:\n";
        told.extend(it.offers.iter().map(|one| offer(&it.execution, one)));
    }
    Ok(told)
}

fn awaited(it: &Awaited) -> String {
    let what = match it.what.as_str() {
        "signal" => "a signal",
        "time" => "a time",
        "execution" => "another execution",
        other => other,
    };
    let of = |what: &str, text: &Option<Text>| text.as_ref().map(|text| format!("{what}{text}"));
    let (until, execution) = (of(", until ", &it.until), of(": ", &it.execution));
    let (until, execution) = (or_nothing(until), or_nothing(execution));
    format!("{} waits for {what}{execution}{until}\n", it.step)
}

fn proposed(id: &Text, revision: u64, it: &Proposal) -> String {
    let of = |key: &str| it.action[key].as_str().map(ToOwned::to_owned);
    let kind = Text::from(of("kind").unwrap_or_default().replace('_', " "));
    let about = of("step")
        .or(of("new_id"))
        .map_or(Text::default(), Text::from);
    let mut told = format!("{} has proposed: {kind} {about}", it.by)
        .trim_end()
        .to_owned();
    if it.hides_value {
        told += ", with a value that only an operator sees";
    } else if let Some(value) = it
        .action
        .get("value")
        .filter(|value| **value != Value::Null)
    {
        told += &format!(", with the value {}", Text::from(value.to_string()));
    }
    told += &format!("\n  {}\n", it.reason);
    for what in ["approve", "reject"] {
        let command = command(what, &[id.as_str()], &format!("--revision {revision}"));
        told += &format!("  {command}\n");
    }
    told
}

/// What has to be filled in is empty, which neither this program nor the server takes.
fn offer(of: &Execution, it: &Offer) -> String {
    let step = it.step.as_ref().map(Text::as_str).unwrap_or_default();
    let id = of.id.as_str();
    let mut more = format!("--revision {} --reason ''", of.revision);
    let told = match it.action.as_str() {
        "happened" => {
            if !it.undo {
                more += " --value ''";
            }
            command("happened", &[id, step], &more)
        }
        "did_not_happen" => command("did-not-happen", &[id, step], &more),
        "run_again" => command("run-again", &[id, step], &more),
        "close" => command("close", &[id], &more),
        "restart" => command("restart", &[id, &format!("{id}-2")], &more),
        other => format!("{other}, which this version of the program does not know"),
    };
    let mut notes = Vec::new();
    // It is said at the top already if it is the same.
    let reason = it.reason.as_ref().filter(|_| it.reason != of.reason);
    notes.extend(reason.map(ToString::to_string));
    if it.undo {
        notes.push("this is about its undo".to_owned());
    }
    if let Some(key) = &it.idempotency_key {
        notes.push(format!("ask with the key {key}"));
    }
    if let Some(next) = &it.leads_to {
        let step = next.step.as_ref().map(|step| format!(" at {step}"));
        let undoes: Vec<_> = next.undoes.iter().map(Text::as_str).collect();
        let undoes = if undoes.is_empty() {
            String::new()
        } else {
            format!(", undoes {}", undoes.join(", "))
        };
        notes.push(format!(
            "then it is {}{}{undoes}",
            next.state,
            or_nothing(step)
        ));
    }
    if it.needs_approval {
        notes.push("another person has to approve it".to_owned());
    }
    let notes: String = notes.iter().map(|note| format!("      {note}\n")).collect();
    format!("  {told}\n{notes}")
}

pub(crate) fn events(answer: &[u8]) -> Told {
    page(
        answer,
        ["AT", "STEP", "WHAT", "BY", "REASON"],
        |it: Event| {
            let undo = if it.undo { "undo of " } else { "" };
            let attempt = it.attempt.map(|number| format!(" #{number}"));
            let step = it
                .step
                .map(|step| format!("{undo}{step}{}", or_nothing(attempt)));
            let of = |text: Option<Text>| or_nothing(text.map(|text| format!(" {text}")));
            let approved = it.approved_by.map(|by| format!(", approved by {by}"));
            [
                it.at.to_string(),
                or_nothing(step),
                format!("{}{}{}", it.what, of(it.detail), of(it.execution)),
                format!("{}{}", or_nothing(it.by), or_nothing(approved)),
                or_nothing(it.reason),
            ]
        },
    )
}

pub(crate) fn definition(answer: &[u8]) -> Told {
    understand(answer).map(|it: Definition| it.show())
}

pub(crate) fn definitions(answer: &[u8]) -> Told {
    let Page { items, .. }: Page<Definition> = understand(answer)?;
    let shown: Vec<_> = items.iter().map(Definition::show).collect();
    Ok(shown.join("\n"))
}

pub(crate) fn acted(id: &str, answer: &[u8]) -> Told {
    let Acted { outcome, revision } = understand(answer)?;
    Ok(match outcome.as_str() {
        "applied" => format!("It is done. {id} has now the revision {revision}\n"),
        "proposed" => {
            let approve = command("approve", &[id], &format!("--revision {revision}"));
            format!(
                "Nothing has happened yet: another person has to approve it with\n  {approve}\n"
            )
        }
        other => format!("{other}, revision {revision}\n"),
    })
}

fn by(by: Option<Actor>, reason: Option<Text>) -> String {
    let (by, reason) = (
        by.map(|it| format!(" by {it}")),
        reason.map(|it| format!(": {it}")),
    );
    or_nothing(by) + &or_nothing(reason)
}

pub(crate) fn store(answer: &[u8]) -> Told {
    let it: Store = understand(answer)?;
    let mode = match it.mode.as_str() {
        "open" => "open",
        "draining" => "draining: it takes no new executions",
        "stopped" => "stopped: it takes no new executions, and no step begins",
        other => other,
    };
    let set = by(it.by, it.reason);
    let set = it.at.map(|at| format!("  since {at}{set}\n"));
    let set = or_nothing(set);
    let encryption = if it.requires_encryption {
        "It takes only executions that are encrypted\n"
    } else {
        ""
    };
    let left = if it.is_done {
        "Every execution has ended"
    } else {
        "There are executions that have not ended"
    };
    Ok(format!("The store is {mode}\n{set}{encryption}{left}\n"))
}

pub(crate) fn schedules(answer: &[u8]) -> Told {
    let head = ["NAME", "WORKFLOW", "TIMES", "NEXT", "LAST", "STATE"];
    page(answer, head, |it: Schedule| {
        let state = if it.is_held {
            format!("held{}", by(it.by, it.reason))
        } else if !it.has_runner {
            "no runner has it".to_owned()
        } else if it.is_running {
            "running".to_owned()
        } else {
            String::new()
        };
        [
            it.name.to_string(),
            it.workflow.to_string(),
            format!("{} {}", it.cron, it.zone),
            or_nothing(it.next),
            or_nothing(it.last),
            state,
        ]
    })
}

pub(crate) fn runners(answer: &[u8]) -> Told {
    page(answer, ["NAME", "SEEN", "WORKFLOWS"], |it: Runner| {
        let workflows = it.workflows.iter();
        let workflows =
            workflows.map(|it| format!("{} {} {}", it.workflow, it.version, it.fingerprint));
        let workflows: Vec<_> = workflows.collect();
        [
            it.name.to_string(),
            it.seen_at.to_string(),
            workflows.join(", "),
        ]
    })
}

pub(crate) fn audit(answer: &[u8]) -> Told {
    let head = ["AT", "WHO", "WHAT", "ABOUT", "OUTCOME", "REASON"];
    page(answer, head, |it: AuditEntry| {
        [
            it.at.to_string(),
            it.by.to_string(),
            it.what.to_string(),
            or_nothing(it.target),
            or_nothing(it.outcome),
            or_nothing(it.reason),
        ]
    })
}

pub(crate) fn audit_check(answer: &[u8]) -> Answer {
    let it: AuditCheck = understand(answer)?;
    let since = it
        .open_since
        .map(|since| format!(", the oldest of {since}"));
    let mut told = format!(
        "{} entries are as they were written, {} are not sealed yet{}\n",
        it.entries,
        it.open,
        or_nothing(since)
    );
    if let Some(seal) = it.archived_to {
        told += &format!(
            "Those up to the seal {seal} are in files, which have to be checked where they are\n"
        );
    }
    told.extend(
        it.broken
            .iter()
            .map(|broken| format!("NOT AS IT WAS: {broken}\n")),
    );
    Ok(Said {
        text: told,
        is_no: !it.broken.is_empty(),
    })
}

pub(crate) fn check(answer: &[u8]) -> Answer {
    let it: Check = understand(answer)?;
    let mut told = String::new();
    if !it.unfit.is_empty() {
        let rows = it.unfit.iter().map(|one| {
            let step = or_nothing(one.step.clone());
            [
                one.execution.to_string(),
                one.workflow.to_string(),
                step,
                one.reason.to_string(),
            ]
        });
        told = table(["ID", "WORKFLOW", "STEP", "REASON"], rows.collect());
    }
    told += &format!("{} can go on, {} cannot\n", it.fit, it.unfit.len());
    Ok(Said {
        text: told,
        is_no: !it.unfit.is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// SQL that sets a restored store aside names nobody.
    #[test]
    fn cli_003_a_reason_is_told_without_the_one_who_gave_it() {
        let answer = json!({
            "mode": "stopped", "at": "2026-12-30T03:00:00Z", "reason": "restored",
            "requires_encryption": false, "is_done": false,
        });
        let told = store(answer.to_string().as_bytes()).ok().unwrap();
        let since = "\n  since 2026-12-30T03:00:00Z: restored\n";
        assert!(told.contains(since), "{told}");

        let schedule = json!({
            "name": "tidy", "workflow": "tidy", "cron": "10 3 * * *", "zone": "Asia/Seoul",
            "is_running": false, "has_runner": true, "is_held": true, "reason": "restored",
        });
        let answer = json!({ "items": [schedule] });
        let told = schedules(answer.to_string().as_bytes()).ok().unwrap();
        assert!(told.contains("held: restored\n"), "{told}");
    }

    #[test]
    fn cli_005_nothing_turns_a_line_around() {
        for hidden in ['\u{202e}', '\u{61c}', '\u{200b}', '\u{1b}', '\r'] {
            let told = Text::from(format!("pay{hidden}lave"));
            assert!(!told.as_str().contains(hidden), "{told}");
        }
        let archived = json!({"entries": 3, "archived_to": 2, "open": 0, "broken": []});
        let told = audit_check(archived.to_string().as_bytes()).ok().unwrap();
        assert!(told.text.contains("up to the seal 2 are in files"));
    }
}
