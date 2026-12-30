//! What `check`, `gate` and `audit` run.

use crate::{PUBLISHED, Result, api, docs, rules, size, templates};
use std::process::Command;
use std::time::Instant;

/// Names the database for the tests that are ignored without one.
const DATABASE: &str = "RANVIER_TEST_PG";

/// No package gets to run a script.
const INSTALL: &str = "ci --ignore-scripts --no-audit --no-fund";

/// The pages of Studio.
const STUDIO: &str = "studio/web";

/// The pages of the shop that has everything.
const SHOP: &str = "examples/reference/web";

/// Something that has not ended after so many seconds never will, and says where it stands.
const LONGEST: &str = "1500";

/// The tag of the last release. What was written for it still compiles: until 1.0 a new
/// minor version may break that, but this repository does it on purpose or not at all.
pub(crate) const BEFORE: &str = "v0.60.0";

/// One thing to run, and its output if it fails.
pub(crate) struct Step {
    name: String,
    run: Box<dyn FnOnce() -> Result + Send>,
}

pub(crate) fn step(name: impl Into<String>, run: impl FnOnce() -> Result + Send + 'static) -> Step {
    Step {
        name: name.into(),
        run: Box::new(run),
    }
}

/// A cargo call whose output is shown only if it fails. Every group of calls
/// has a target directory: other flags would build everything again in a
/// shared one.
pub(crate) fn cargo(target: &str, arguments: &str, environment: &[(&str, &str)]) -> Step {
    let mut command = limited("cargo");
    // `cargo xtask` runs under a toolchain already; `+toolchain` has to win.
    command
        .env_remove("RUSTUP_TOOLCHAIN")
        .env_remove("CARGO")
        .args(arguments.split_whitespace())
        .env("CARGO_TARGET_DIR", format!("target/{target}"))
        .envs(environment.iter().copied());
    step(format!("cargo {arguments}"), move || capture(command))
}

/// A call of npm for one of the directories with a `package.json`.
fn npm(directory: &str, arguments: &str) -> Step {
    let mut command = limited(if cfg!(windows) { "npm.cmd" } else { "npm" });
    command
        .args(arguments.split_whitespace())
        .current_dir(directory)
        .env("ASTRO_TELEMETRY_DISABLED", "1");
    if let Ok(here) = std::env::current_dir() {
        command.env("CARGO_TARGET_DIR", here.join("target/gate"));
    }
    step(format!("npm {arguments} ({directory})"), move || {
        capture(command)
    })
}

/// This program, which is stopped with everything it has started if it takes too long. Only
/// where the gate runs is there something that does that.
fn limited(program: &str) -> Command {
    if cfg!(target_os = "linux") {
        let mut command = Command::new("timeout");
        command.args(["--kill-after=10", LONGEST, program]);
        command
    } else {
        Command::new(program)
    }
}

fn capture(mut command: Command) -> Result {
    let output = command
        .output()
        .map_err(|error| format!("cannot start {:?}: {error}", command.get_program()))?;
    if output.status.success() {
        return Ok(());
    }
    let late = match output.status.code() {
        Some(124 | 137) => format!("\nit was stopped after {LONGEST} seconds"),
        _ => String::new(),
    };
    Err(format!(
        "{}{}{late}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .into())
}

/// Runs the lanes side by side and the steps of a lane one after another.
/// A failure does not stop the others: one run shows everything there is to fix.
pub(crate) fn run(lanes: Vec<Vec<Step>>) -> Result {
    let started = Instant::now();
    let failed: Vec<String> = std::thread::scope(|scope| {
        let lanes: Vec<_> = lanes
            .into_iter()
            .map(|lane| {
                scope.spawn(move || {
                    let mut failed = Vec::new();
                    for step in lane {
                        let begun = Instant::now();
                        let result = (step.run)();
                        let seconds = begun.elapsed().as_secs_f32();
                        match result {
                            Ok(()) => println!("ok    {seconds:>6.1}s  {}", step.name),
                            Err(error) => {
                                println!("FAIL  {seconds:>6.1}s  {}\n{error}", step.name);
                                failed.push(step.name);
                            }
                        }
                    }
                    failed
                })
            })
            .collect();
        lanes
            .into_iter()
            .flat_map(|lane| lane.join().unwrap_or(vec!["a lane panicked".to_owned()]))
            .collect()
    });
    let seconds = started.elapsed().as_secs_f32();
    if failed.is_empty() {
        println!("passed in {seconds:.0}s");
        Ok(())
    } else {
        Err(format!("failed in {seconds:.0}s:\n  {}", failed.join("\n  ")).into())
    }
}

/// The steps `check` and `gate` share.
fn quick() -> Vec<Step> {
    vec![
        cargo("gate", "fmt --all -- --check", &[]),
        step("rules between crates", rules::check),
        step("code in the guides", docs::compare),
        step("templates", templates::compare),
        step("code size", || size::check().map(drop)),
        cargo(
            "gate",
            "clippy --locked --workspace --all-targets --all-features -- -D warnings",
            &[],
        ),
        cargo(
            "gate",
            "test --locked --no-fail-fast --workspace --all-features",
            &[],
        ),
    ]
}

/// Runs on every system, without PostgreSQL and Node.
pub(crate) fn check() -> Result {
    run(vec![quick()])
}

/// Decides whether a commit is good. Its answer has to be the same tomorrow:
/// nothing here asks a list that others change (see [`audit`]).
pub(crate) fn gate() -> Result {
    let here = std::env::current_dir()?;
    if cfg!(windows) || here.starts_with("/mnt") {
        return Err("the gate runs on Linux, in a clone on its own file system \
                    (WSL: below $HOME, not /mnt); use `cargo xtask check` here"
            .into());
    }
    let commit = Command::new("git")
        .args(["describe", "--always", "--dirty"])
        .output()?;
    println!("commit {}", String::from_utf8_lossy(&commit.stdout).trim());

    // The lock files name every byte this downloads; nothing below needs a
    // network.
    run(vec![
        vec![cargo("gate", "fetch --locked", &[])],
        vec![
            npm("site", INSTALL),
            npm("clients", INSTALL),
            npm(STUDIO, INSTALL),
            npm(SHOP, INSTALL),
            // The same one for both.
            npm(STUDIO, "run browser"),
        ],
    ])?;

    if std::env::var_os(DATABASE).is_none() {
        return Err(format!(
            "the gate needs a PostgreSQL to test with: {DATABASE}=postgres://user:password@host/database"
        )
        .into());
    }
    let mut latest = quick();
    latest.push(cargo(
        "gate",
        "doc --locked --workspace --no-deps --all-features",
        &[("RUSTDOCFLAGS", "-Dwarnings")],
    ));
    latest.push(step("a new project of each template", templates::test));
    // Clients that are made of an OpenAPI document ask the server it describes.
    latest.push(npm("clients", "run check"));
    // Two people look after two services in a browser.
    latest.push(npm(STUDIO, "run build"));
    latest.push(npm(STUDIO, "test"));
    // A customer, the warehouse, and operators with Studio and a terminal.
    latest.push(npm(SHOP, "run build"));
    latest.push(npm(SHOP, "test"));
    latest.push(step("public API", api::compare));
    latest.push(cargo(
        "gate",
        "deny --offline --locked check bans licenses sources",
        &[],
    ));

    let oldest = oldest_toolchain()?;
    let mut other = vec![cargo(
        "oldest",
        &format!(
            "+{oldest} test --locked --no-fail-fast --workspace --exclude xtask --all-features"
        ),
        &[],
    )];
    other.extend(alone()?);
    let database = vec![cargo(
        "database",
        "test --locked --no-fail-fast -p ranvier -p ranvier-audit -p example-alert-delivery -p example-once -p example-reference -p example-retention --all-features --lib --bins -- --ignored",
        &[],
    )];
    // It fails if a link leads nowhere.
    let site = vec![npm("site", "run build")];
    let libraries = PUBLISHED
        .iter()
        .filter(|package| **package != "ranvier-cli");
    let libraries: String = libraries.map(|package| format!(" -p {package}")).collect();
    let compatible = vec![cargo(
        "semver",
        &format!(
            "semver-checks --baseline-rev {BEFORE} --release-type minor --all-features{libraries}"
        ),
        &[],
    )];
    run(vec![latest, other, database, site, compatible])
}

/// Compiles each published crate as its users do: by itself, without
/// features, with each one and with all. A build of the whole workspace merges
/// the features and hides a missing one.
fn alone() -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    for package in PUBLISHED {
        let mut choices = vec!["--no-default-features".to_owned()];
        let features = rules::features(package)?;
        choices.extend(
            features
                .iter()
                .map(|feature| format!("--no-default-features --features {feature}")),
        );
        if !features.is_empty() {
            choices.push("--all-features".to_owned());
        }
        steps.extend(choices.iter().map(|choice| {
            cargo(
                "alone",
                &format!("check --locked -p {package} {choice}"),
                &[("RUSTFLAGS", "-Dwarnings")],
            )
        }));
    }
    Ok(steps)
}

fn oldest_toolchain() -> Result<String> {
    let manifest = std::fs::read_to_string("Cargo.toml")?;
    manifest
        .lines()
        .find_map(|line| line.strip_prefix("rust-version = "))
        .map(|version| version.trim_matches('"').to_owned())
        .ok_or_else(|| "Cargo.toml has no rust-version".into())
}

pub(crate) fn audit() -> Result {
    run(vec![
        vec![cargo("gate", "deny --locked check advisories", &[])],
        // These packages read only our own files, and nothing of them is published.
        // A malicious one is always critical.
        vec![
            npm("site", "audit --audit-level=critical"),
            npm("clients", "audit --audit-level=critical"),
            npm(STUDIO, "audit --audit-level=critical"),
            npm(SHOP, "audit --audit-level=critical"),
        ],
    ])
}
