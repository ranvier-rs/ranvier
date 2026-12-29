//! The definitions of workflows: how they look, and what has changed in them.

use crate::inspector::{Trouble, understand};
use crate::seen::Text;
use crate::{Answer, Said};
use clap::{Args, Subcommand};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The definitions that `plans` of an application writes, or `ranvier ops plans --json`
#[derive(Args, Debug)]
pub(crate) struct Schematic {
    #[command(subcommand)]
    what: What,
}

#[derive(Debug, Subcommand)]
enum What {
    /// Shows the steps of every workflow
    Show {
        /// `-` is what comes in
        file: PathBuf,
    },
    /// Shows what has changed. It ends with 1 if something has
    Diff {
        /// `-` is what comes in
        old: PathBuf,
        new: PathBuf,
    },
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Definition {
    pub(crate) workflow: Text,
    version: Text,
    fingerprint: Text,
    plan: Value,
}

/// The file of an application is a list, the answer of the Inspector a page.
#[derive(Deserialize)]
#[serde(untagged)]
enum Written {
    List(Vec<Definition>),
    Page { items: Vec<Definition> },
}

impl Schematic {
    pub(crate) fn run(&self) -> Answer {
        match &self.what {
            What::Show { file } => {
                let shown: Vec<_> = read(file)?.iter().map(Definition::show).collect();
                Ok(Said::yes(shown.join("\n")))
            }
            What::Diff { old, new } => {
                let text = compare(&read(old)?, &read(new)?);
                let is_no = !text.is_empty();
                Ok(Said { text, is_no })
            }
        }
    }
}

fn read(file: &Path) -> Result<Vec<Definition>, Trouble> {
    let usage = |why: String| Trouble::Usage(format!("{}: {why}", file.display()));
    let mut text = Vec::new();
    let read = if file == Path::new("-") {
        std::io::stdin().read_to_end(&mut text).map(drop)
    } else {
        std::fs::read(file).map(|read| text = read)
    };
    read.map_err(|error| usage(error.to_string()))?;
    let written = understand(&text);
    match written.map_err(|_| usage("these are no definitions of workflows".to_owned()))? {
        Written::List(all) | Written::Page { items: all } => Ok(all),
    }
}

impl Definition {
    pub(crate) fn show(&self) -> String {
        let Self {
            workflow, version, ..
        } = self;
        let mut shown = format!("{workflow} {version}\n");
        for line in self.lines() {
            shown += &format!("    {line}\n");
        }
        shown
    }

    /// A line for each step and lane, with its address and all that is said about it.
    fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        nodes(&self.plan, "", &mut lines);
        let width = lines
            .iter()
            .map(|(at, _)| at.as_str().chars().count())
            .max();
        let width = width.unwrap_or_default();
        let line = |(at, about)| format!("{at:width$}  {about}").trim_end().to_owned();
        lines.into_iter().map(line).collect()
    }
}

/// What this program does not know is there as well, as the application wrote it.
fn nodes(plan: &Value, at: &str, lines: &mut Vec<(Text, Text)>) {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let name = |value: &Value| value["name"].as_str().unwrap_or("?").to_owned();
    for node in list(&plan["nodes"]) {
        for (kind, node) in node.as_object().into_iter().flatten() {
            let at = format!("{at}{}", name(node));
            let mut about: Vec<_> = match kind.as_str() {
                "step" => Vec::new(),
                "all" => vec!["all of".to_owned()],
                "each" => vec!["for each".to_owned()],
                "choose" => vec!["one of".to_owned()],
                other => vec![other.to_owned()],
            };
            about.extend(details(node, &["name", "lanes", "lane", "arms"]));
            lines.push((at.clone().into(), about.join(", ").into()));
            let mut lane = |lane: &Value, plan: &Value, name: &str| {
                let at = format!("{at}/{name}");
                let about = details(lane, &["plan", "name", "nodes"]).join(", ");
                lines.push((at.clone().into(), about.into()));
                nodes(plan, &format!("{at}/"), lines);
            };
            for one in list(&node["lanes"]) {
                lane(&one, &one["plan"], &name(&one["plan"]));
            }
            if let Some(one) = node.get("lane") {
                lane(one, &one["plan"], "*");
            }
            for arm in list(&node["arms"]) {
                lane(&arm, &arm, &name(&arm));
            }
        }
    }
}

fn details(of: &Value, without: &[&str]) -> Vec<String> {
    let all = of.as_object().into_iter().flatten();
    let all = all.filter(|(key, _)| !without.contains(&key.as_str()));
    all.map(|(key, value)| match (key.as_str(), value) {
        ("kind", Value::String(kind)) => kind.clone(),
        (key, Value::Bool(true)) => key.replace('_', " "),
        (key, Value::String(text)) => format!("{key} {text}"),
        (key, Value::Object(_)) => {
            let name = value["name"].as_str().unwrap_or_default();
            let more = details(value, &["name"]).join(", ");
            let more = if more.is_empty() {
                more
            } else {
                format!(" ({more})")
            };
            format!("{key} {name}{more}")
        }
        (key, value) => format!("{key} {value}"),
    })
    .collect()
}

/// Nothing if they are the same.
fn compare(old: &[Definition], new: &[Definition]) -> String {
    let names = old.iter().chain(new).map(|it| &it.workflow);
    let names: BTreeSet<_> = names.collect();
    let mut told = Vec::new();
    for name in names {
        let of = |all: &[Definition]| -> Vec<Definition> {
            all.iter()
                .filter(|it| it.workflow == *name)
                .cloned()
                .collect()
        };
        let (old, new) = (of(old), of(new));
        // While something is deployed there may be several of the same name.
        let only = |all: &[Definition], other: &[Definition]| -> Vec<Definition> {
            let is_there =
                |it: &Definition| other.iter().any(|one| one.fingerprint == it.fingerprint);
            all.iter().filter(|it| !is_there(it)).cloned().collect()
        };
        let (gone, come) = (only(&old, &new), only(&new, &old));
        if gone.is_empty() && come.is_empty() {
            continue;
        }
        let from = if gone.is_empty() { &old } else { &gone };
        let to = if come.is_empty() { &new } else { &come };
        if new.is_empty() {
            told.push(format!("{name} is gone\n"));
        } else if old.is_empty() {
            told.push(format!(
                "new: {}",
                new.iter().map(Definition::show).collect::<String>()
            ));
        } else {
            let pairs = from
                .iter()
                .flat_map(|from| to.iter().map(move |to| (from, to)));
            told.extend(pairs.map(|(from, to)| change(from, to)));
        }
    }
    told.join("\n")
}

fn change(old: &Definition, new: &Definition) -> String {
    let (name, from, to) = (&old.workflow, &old.version, &new.version);
    let mut text = if from == to {
        format!(
            "{name} has changed and still has the version {from}. An execution that has passed \
             a place where they differ cannot go on; the command `check` of the application \
             finds those\n"
        )
    } else {
        format!("{name} {from} -> {to}\n")
    };
    for (sign, line) in differences(&old.lines(), &new.lines()) {
        text += &format!("  {sign} {line}\n");
    }
    text
}

/// All lines, those that are only in `old` with a `-`, and those only in `new` with a `+`.
fn differences<'a>(old: &'a [String], new: &'a [String]) -> Vec<(char, &'a str)> {
    // The two are not aligned by the width of the longest address.
    let words = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let is_same = |a: usize, b: usize| words(&old[a]) == words(&new[b]);
    // How many lines the rests have in common.
    let mut common = vec![vec![0; new.len() + 1]; old.len() + 1];
    for a in (0..old.len()).rev() {
        for b in (0..new.len()).rev() {
            common[a][b] = if is_same(a, b) {
                common[a + 1][b + 1] + 1
            } else {
                common[a + 1][b].max(common[a][b + 1])
            };
        }
    }
    let (mut a, mut b) = (0, 0);
    let mut all = Vec::new();
    while a < old.len() || b < new.len() {
        if a < old.len() && b < new.len() && is_same(a, b) {
            all.push((' ', new[b].as_str()));
            (a, b) = (a + 1, b + 1);
        } else if b == new.len() || a < old.len() && common[a + 1][b] >= common[a][b + 1] {
            all.push(('-', old[a].as_str()));
            a += 1;
        } else {
            all.push(('+', new[b].as_str()));
            b += 1;
        }
    }
    all
}
