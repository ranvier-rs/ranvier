//! Which crate may know which, what the state machine may not know, and
//! whether every rule of the specification has a test.

use crate::{Result, size};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A crate, and what it must not depend on, directly or not.
const NEVER: [(&str, &[&str]); 5] = [
    // An application that only serves HTTP does not pull in the executor.
    ("ranvier-http", &["ranvier", "sqlx"]),
    ("ranvier-openapi", &["ranvier", "sqlx"]),
    // A cycle here made 0.59 write its HTTP server twice.
    ("ranvier", &["ranvier-inspector"]),
    // The tool talks to the operations API, never to the journal.
    ("ranvier-cli", &["ranvier", "sqlx"]),
    ("ranvier-studio", &["ranvier", "sqlx"]),
];

/// What only a browser can show.
const BROWSER_TESTS: &str = "studio/web/tests/studio.spec.ts";

/// `next(definition, journal)` decides from its arguments alone.
const MACHINE: &str = "crates/ranvier/src/machine";
const MACHINE_NEVER: [&str; 8] = [
    "async",
    "await",
    "env",
    "fs",
    "sqlx",
    "tokio",
    "Instant",
    "SystemTime",
];

pub(crate) fn check() -> Result {
    let mut broken = Vec::new();
    for (package, never) in NEVER {
        let dependencies = dependencies(package)?;
        for other in never {
            if dependencies.contains(*other) {
                broken.push(format!("{package} depends on {other}"));
            }
        }
    }
    for file in size::rust_files(Path::new(MACHINE))? {
        for name in forbidden(size::tokens(&file)?, &MACHINE_NEVER) {
            broken.push(format!("{} uses `{name}`", file.display()));
        }
    }
    broken.extend(specification()?);
    if broken.is_empty() {
        Ok(())
    } else {
        Err(broken.join("\n").into())
    }
}

/// The names of all packages `package` is built with.
fn dependencies(package: &str) -> Result<BTreeSet<String>> {
    let output = Command::new("cargo")
        .args(["tree", "--locked", "--all-features", "--edges", "normal"])
        .args(["--prefix", "none", "--format", "{p}", "--package", package])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let tree = String::from_utf8(output.stdout)?;
    Ok(tree
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect())
}

/// The features a package declares, without `default`.
pub(crate) fn features(package: &str) -> Result<Vec<String>> {
    let directory = match package {
        "ranvier-cli" => PathBuf::from("cli"),
        _ => Path::new("crates").join(package),
    };
    let manifest = std::fs::read_to_string(directory.join("Cargo.toml"))?;
    Ok(manifest
        .lines()
        .skip_while(|line| *line != "[features]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once(" = "))
        .map(|(name, _)| name.to_owned())
        .filter(|name| name != "default" && !name.starts_with('#'))
        .collect())
}

fn forbidden(tokens: TokenStream, never: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for token in tokens {
        match token {
            TokenTree::Group(group) => found.extend(forbidden(group.stream(), never)),
            TokenTree::Ident(name) if never.iter().any(|other| name == other) => {
                found.insert(name.to_string());
            }
            _ => {}
        }
    }
    found
}

/// A rule is a table row `| RUN-001 | … |` in docs/spec. Its tests are the
/// functions whose name starts with `run_001_`.
fn specification() -> Result<Vec<String>> {
    let mut rules = BTreeSet::new();
    let mut broken = Vec::new();
    for entry in std::fs::read_dir("docs/spec")? {
        for line in std::fs::read_to_string(entry?.path())?.lines() {
            let first = line
                .strip_prefix("| ")
                .and_then(|rest| rest.split(' ').next());
            if let Some(rule) = first.and_then(rule_id)
                && !rules.insert(rule.clone())
            {
                broken.push(format!("rule {rule} is there twice"));
            }
        }
    }
    let mut tested = BTreeSet::new();
    for directory in ["crates", "cli", "studio"] {
        for file in size::rust_files(Path::new(directory))? {
            tested.extend(tested_rules(size::tokens(&file)?));
        }
    }
    tested.extend(titles(&std::fs::read_to_string(BROWSER_TESTS)?));
    broken.extend(
        rules
            .difference(&tested)
            .map(|rule| format!("rule {rule} has no test")),
    );
    broken.extend(
        tested
            .difference(&rules)
            .map(|rule| format!("a test names {rule}, which is no rule")),
    );
    Ok(broken)
}

/// `RUN-001` from `RUN-001` or `run_001`.
fn rule_id(text: &str) -> Option<String> {
    let (area, number) = text.split_once(['-', '_'])?;
    let is_rule = area.len() == 3
        && area.chars().all(|c| c.is_ascii_alphabetic())
        && number.len() == 3
        && number.chars().all(|c| c.is_ascii_digit());
    is_rule.then(|| format!("{}-{number}", area.to_ascii_uppercase()))
}

/// The rules named by `test("STU-010 …"`.
fn titles(script: &str) -> BTreeSet<String> {
    let titles = script.split("\ntest(\"").skip(1);
    titles
        .filter_map(|title| title.get(..7).and_then(rule_id))
        .collect()
}

/// The rules named by functions with a `#[test]` of any kind.
fn tested_rules(tokens: TokenStream) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut is_test = false;
    let mut after_fn = false;
    for token in tokens {
        match token {
            TokenTree::Group(group) => {
                let text = group.stream().to_string();
                let attribute = text.split('(').next().unwrap_or_default().trim();
                if attribute == "test" || attribute.ends_with(":: test") {
                    is_test = true;
                }
                found.extend(tested_rules(group.stream()));
            }
            TokenTree::Ident(name) if name == "fn" => after_fn = true,
            TokenTree::Ident(name) if after_fn => {
                after_fn = false;
                let name = name.to_string();
                if std::mem::take(&mut is_test)
                    && let Some(rule) = name.get(..7).and_then(rule_id)
                {
                    found.insert(rule);
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_tested_by_a_test_that_starts_with_its_number() {
        let source = "
            mod tests {
                #[test] fn run_001_starts() {}
                #[tokio::test(start_paused = true)] async fn run_002_waits() {}
                fn run_003_is_a_helper() {}
                #[test] fn runs_everything() {}
            }";
        let found = tested_rules(source.parse().unwrap());
        assert_eq!(found, ["RUN-001", "RUN-002"].map(str::to_owned).into());
    }

    #[test]
    fn a_rule_is_tested_in_a_browser() {
        let script = "// test(\"STU-003\n\ntest(\"STU-001 one\", …);\ntest(\"other\");\n";
        assert_eq!(titles(script), ["STU-001".to_owned()].into());
    }

    #[test]
    fn a_name_the_machine_must_not_use_is_found_at_any_depth() {
        let source = "fn next() { if true { let now = std::time::Instant::now(); } }";
        let found = forbidden(source.parse().unwrap(), &MACHINE_NEVER);
        assert_eq!(found, ["Instant".to_owned()].into());
        // Not in a comment or a string.
        let source = "// tokio\nfn next() { f(\"tokio\"); }";
        assert!(forbidden(source.parse().unwrap(), &MACHINE_NEVER).is_empty());
    }
}
