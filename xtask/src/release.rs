//! What a release needs besides a commit that passes the gate.

use crate::{Result, docs, steps};
use std::path::Path;
use std::process::Command;

/// Where a change of one place has to be noticed by a test.
const MACHINE: &str = "crates/ranvier/src/machine/**";

/// Changes that no test can notice, and why.
const EQUAL: [(&str, &str); 1] = [(
    "replace == with != in State::fold",
    "a short way past records of which `first_given` finds out the same",
)];

/// Some changes never stop asking for memory. This ends them.
const MEMORY: &str = "prlimit --data=2500000000";

/// All of it, also if something fails: one run shows everything there is to do.
pub(crate) fn check() -> Result {
    let failed: Vec<String> = [
        steps::run(vec![vec![
            steps::step("version and changes", ready),
            steps::step("every page in Korean", docs::translated),
        ]]),
        steps::gate(),
        steps::audit(),
        steps::run(vec![vec![
            // It packs every crate and builds it from that alone.
            steps::cargo("gate", "publish --workspace --dry-run --locked", &[]),
            steps::cargo("gate", "run --release --locked -p bench -- http", &[]),
            steps::step("changes that no test notices", mutants),
        ]]),
    ]
    .into_iter()
    .filter_map(|result| result.err().map(|error| error.to_string()))
    .collect();
    if failed.is_empty() {
        println!("ready to be published");
        Ok(())
    } else {
        Err(failed.join("\n").into())
    }
}

fn ready() -> Result {
    let manifest = std::fs::read_to_string("Cargo.toml")?;
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = "))
        .ok_or("Cargo.toml has no version")?
        .trim_matches('"');
    unready(version, &std::fs::read_to_string("CHANGELOG.md")?)?;
    if steps::BEFORE.trim_start_matches('v') == version {
        return Err(format!("{version} is released already").into());
    }
    // What this version writes, for all later ones to read.
    for kept in [
        format!("crates/ranvier/formats/{version}.jsonl"),
        format!("crates/ranvier/formats/shelf-{version}.jsonl"),
        format!("crates/ranvier-inspector/openapi/before/{version}.json"),
    ] {
        if !Path::new(&kept).is_file() {
            return Err(format!("{kept} is missing, see CONTRIBUTING.md").into());
        }
    }
    // The tag makes this image. The pages say which one to take.
    let image = format!("ghcr.io/ranvier-rs/studio:{version}");
    for page in ["guides/studio.md", "ko/guides/studio.md"] {
        let page = format!("site/src/content/docs/{page}");
        if !std::fs::read_to_string(&page)?.contains(&image) {
            return Err(format!("{page} does not name {image}").into());
        }
    }
    Ok(())
}

fn unready(version: &str, changes: &str) -> Result {
    if version.contains('-') {
        return Err(format!("{version} is not the version of a release").into());
    }
    let mut sections = changes.split("\n## ").skip(1);
    let next = sections.next().unwrap_or_default();
    if next.trim_end_matches(['-', '\n']) != "[Unreleased]" {
        return Err("CHANGELOG.md: something is still under [Unreleased]".into());
    }
    if !sections.any(|section| section.starts_with(&format!("[{version}] — 20"))) {
        return Err(format!("CHANGELOG.md has no [{version}] with its date").into());
    }
    Ok(())
}

/// Changes the state machine in one place after another and runs the tests.
fn mutants() -> Result {
    let output = Command::new("cargo")
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("CARGO")
        .env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER", MEMORY)
        .env("CARGO_PROFILE_TEST_DEBUG", "0")
        .args(["mutants", "-p", "ranvier", "-f", MACHINE, "-j", "4"])
        .args(["--output", "target", "--colors", "never"])
        .output()?;
    // 2: some were not noticed. 3: some never ended, and that is noticed.
    if !matches!(output.status.code(), Some(0 | 2 | 3)) {
        return Err(format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let missed = std::fs::read_to_string("target/mutants.out/missed.txt")?;
    let missed: Vec<&str> = missed.lines().filter(|line| !is_equal(line)).collect();
    if missed.is_empty() {
        Ok(())
    } else {
        Err(missed.join("\n").into())
    }
}

fn is_equal(line: &str) -> bool {
    let change = line.split_once(": ").map(|(_, change)| change);
    EQUAL.iter().any(|(equal, _)| change == Some(*equal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_has_a_version_and_its_changes() {
        let changes = "# Changelog\n\n---\n\n## [Unreleased]\n\n---\n\n## [0.60.0] — 2027-01-05\n";
        assert!(unready("0.60.0", changes).is_ok());
        for (from, to) in [
            ("## [0.60.0] — 2027", "## [0.60.0] — soon"),
            ("## [0.60.0]", "## [0.59.0]"),
            ("[Unreleased]\n", "[Unreleased]\n\n- **Something** new.\n"),
        ] {
            assert!(
                unready("0.60.0", &changes.replace(from, to)).is_err(),
                "{to}"
            );
        }
        assert!(unready("0.60.0-dev", changes).is_err());
    }
}
