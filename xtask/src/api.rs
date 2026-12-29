//! The public API of each crate as a file, so that a change shows in the diff
//! of the commit that makes it.

use crate::{PUBLISHED, Result};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

/// The crates of others whose names may appear in the public API. A breaking
/// release of one of them is a breaking release of Ranvier, so adding one here
/// is a decision, not a fix.
const BORROWED: [&str; 15] = [
    // Every value goes through the journal. `serde` itself is only its front.
    "serde_core",
    // A value that is not typed yet: the claims of a caller. 1.0 since 2017.
    "serde_json",
    // The pool of the application, and the transaction of a step: `sqlx`.
    "sqlx_core",
    "sqlx_postgres",
    // A stream of items is one for whoever takes it. Its own crate since 2018.
    "futures_core",
    // Requests and responses are the ones of every other crate, so that what
    // exists for them can be used. All of them are 1.x.
    "http",
    "http_body",
    "bytes",
    // A layer or a service that exists is used as it is. 0.3 since 2019.
    "tower_layer",
    "tower_service",
    // The contract says what a type looks like. 1.0 since 2025.
    "schemars",
    // Only with a feature of its name: the rules of a type are written with it. It
    // is not 1.0 yet.
    "validator",
    // The span of an attempt, so that whoever looks after traces can go on with one. 0.1
    // since 2019.
    "tracing",
    "tracing_core",
    // What a subscriber is made of: the layer of `ranvier-observe`. 0.3 since 2021.
    "tracing_subscriber",
];

pub(crate) fn compare() -> Result {
    let mut broken = Vec::new();
    for (package, now) in every_api()? {
        let path = file(package);
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        broken.extend(strangers(&now).into_iter().map(|stranger| {
            format!("{package}: `{stranger}` is not in the list of borrowed crates")
        }));
        let (old, new): (BTreeSet<_>, BTreeSet<_>) =
            (before.lines().collect(), now.lines().collect());
        broken.extend(
            old.difference(&new)
                .map(|line| format!("{package}: - {line}")),
        );
        broken.extend(
            new.difference(&old)
                .map(|line| format!("{package}: + {line}")),
        );
        if !path.is_file() {
            broken.push(format!("{} is missing", path.display()));
        }
    }
    if broken.is_empty() {
        Ok(())
    } else {
        broken.push("If the change is meant: `cargo xtask api --write`".to_owned());
        Err(broken.join("\n").into())
    }
}

pub(crate) fn write() -> Result {
    for (package, now) in every_api()? {
        std::fs::write(file(package), now)?;
    }
    Ok(())
}

fn file(package: &str) -> PathBuf {
    PathBuf::from(format!("api/{package}.txt"))
}

/// The library crates and their public items, one a line.
fn every_api() -> Result<Vec<(&'static str, String)>> {
    PUBLISHED
        .into_iter()
        .filter(|package| *package != "ranvier-cli")
        .map(|package| Ok((package, api(package)?)))
        .collect()
}

fn api(package: &str) -> Result<String> {
    // The description of a crate as JSON is not stable yet; the pinned
    // toolchain and the version of `public-api` in Cargo.lock fit each other.
    let output = Command::new("cargo")
        .args([
            "rustdoc",
            "--locked",
            "--lib",
            "--all-features",
            "-p",
            package,
        ])
        .args(["--", "-Zunstable-options", "--output-format", "json"])
        .env("RUSTC_BOOTSTRAP", "1")
        .env("CARGO_TARGET_DIR", "target/api")
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    let json = format!("target/api/doc/{}.json", package.replace('-', "_"));
    let api = public_api::Builder::from_rustdoc_json(json)
        .omit_blanket_impls(true)
        .omit_auto_trait_impls(true)
        .omit_auto_derived_impls(true)
        .build()?;
    Ok(api.items().map(|item| format!("{item}\n")).collect())
}

/// The crates of others in the paths of an API.
fn strangers(api: &str) -> BTreeSet<&str> {
    let own = PUBLISHED.map(|package| package.replace('-', "_"));
    api.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .filter_map(|path| path.split_once("::"))
        .map(|(first, _)| first)
        .filter(|first| first.starts_with(|c: char| c.is_ascii_lowercase()))
        // `str` is the type: `&'static str::describe`.
        .filter(|first| !["alloc", "core", "std", "str"].contains(first))
        .filter(|first| !BORROWED.contains(first) && own.iter().all(|own| own != first))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crate_of_others_is_found_in_a_signature() {
        let api = "pub fn ranvier::Tx::raw(&mut self) -> &mut tokio_postgres::PgConnection\n\
                   pub fn ranvier::Flow::new(alloc::string::String) -> Self::Output";
        assert_eq!(strangers(api), ["tokio_postgres"].into());
    }
}
