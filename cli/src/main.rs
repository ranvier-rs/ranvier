//! The command line of Ranvier: new projects, operations, and what has changed in the
//! definitions of workflows.

mod inspector;
mod mcp;
mod new;
mod ops;
mod plans;
mod seen;
mod tell;

use clap::{Parser, Subcommand};
use inspector::Trouble;
use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;

/// Workflows in several steps: new projects, and what to do about executions.
///
/// It ends with 0 if all is well, with 1 if the answer is no, with 2 if it was asked for
/// something that makes no sense, and with 3 if nobody could answer.
#[derive(Debug, Parser)]
#[command(name = "ranvier", version)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    New(new::New),
    Ops(ops::Ops),
    Schematic(plans::Schematic),
}

/// What there is to say.
#[derive(Debug, PartialEq)]
struct Said {
    text: String,
    /// Whether the answer is no: something does not fit, or is not as it was.
    is_no: bool,
}

impl Said {
    fn yes(text: impl Into<String>) -> Self {
        let text = text.into();
        Self { text, is_no: false }
    }
}

type Answer = Result<Said, Trouble>;

fn main() -> ExitCode {
    let (answer, as_json) = match Args::parse().command {
        Command::New(new) => (new.run(), false),
        Command::Schematic(schematic) => (schematic.run(), false),
        Command::Ops(ops) => {
            let as_json = ops.json;
            (ops.run(), as_json)
        }
    };
    match answer {
        Ok(Said { text, is_no }) => match io::stdout().write_all(text.as_bytes()) {
            // Whoever reads this has seen enough, as with `| head`.
            Err(error) if error.kind() != ErrorKind::BrokenPipe => ExitCode::from(3),
            _ => ExitCode::from(u8::from(is_no)),
        },
        Err(trouble) => {
            let text = trouble.text(as_json);
            _ = writeln!(io::stderr(), "{text}");
            ExitCode::from(trouble.code())
        }
    }
}
