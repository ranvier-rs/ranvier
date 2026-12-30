//! The one way to check this repository: `cargo xtask <command>`.

mod api;
mod docs;
mod release;
mod rules;
mod size;
mod steps;
mod templates;

use std::process::ExitCode;

/// Any error: this tool only reports them.
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// The crates that are published, in the order in which they depend on each other.
const PUBLISHED: [&str; 7] = [
    "ranvier-http",
    "ranvier",
    "ranvier-openapi",
    "ranvier-inspector",
    "ranvier-observe",
    "ranvier-audit",
    "ranvier-cli",
];

const HELP: &str = "\
cargo xtask <command>

  check          the quick part of the gate, on any system
  gate           everything a commit has to pass; its answer depends on the commit alone
  audit          known vulnerabilities; the answer changes from day to day
  release-check  both of them, and everything else a release needs; takes an hour or more
  api [--write]  compare the public API with api/, or write it there
  docs [--write] compare the code in the guides with the examples, or write it there
  templates [--write]
                 compare what `ranvier new` writes with the examples, or make it of them
  size [DIR...]  count code lines, of the crates or of any directory
";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["check"] => steps::check(),
        ["gate"] => steps::gate(),
        ["audit"] => steps::audit(),
        ["release-check"] => release::check(),
        ["api"] => api::compare(),
        ["api", "--write"] => api::write(),
        ["docs"] => docs::compare(),
        ["docs", "--write"] => docs::write(),
        ["templates"] => templates::compare(),
        ["templates", "--write"] => templates::write(),
        ["size"] => size::check().map(|report| print!("{report}")),
        ["size", ref directories @ ..] => size::print(directories),
        _ => {
            eprint!("{HELP}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
