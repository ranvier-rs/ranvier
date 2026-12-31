//! A report that comes line by line, and costs one credit a line. Nobody knows
//! before how long it will be, so the reader pays for the longest one first.
//! What was not read is paid back, whether the report was shorter, the reader
//! leaves, or the process dies.
//!
//! ```text
//! cargo run -p example-streaming          # reads all twelve lines
//! cargo run -p example-streaming -- 7     # leaves after seven
//! ```

#[cfg(test)]
mod tests;

use ranvier::{
    Client, Cx, Failure, Flow, Flows, Items, MemoryStore, Outcome, Runner, StreamWorkflow,
};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;

struct App {
    credit: Arc<Mutex<u32>>,
}

fn locked(credit: &Mutex<u32>) -> MutexGuard<'_, u32> {
    credit.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Serialize, Deserialize)]
struct Report {
    name: String,
    /// It is cut after so many lines.
    at_most: u32,
}

/// How often the position of the reader is saved. Each time is one write to the
/// journal, and what is read after the last one costs nothing.
const PART: u32 = 5;

async fn pay(cx: Cx<App>, report: Report) -> Result<Report, Failure> {
    let mut credit = locked(&cx.credit);
    match credit.checked_sub(report.at_most) {
        Some(rest) => {
            *credit = rest;
            Ok(report)
        }
        None => Err(Failure::refused("there is not enough credit")),
    }
}

async fn pay_back(cx: Cx<App>, report: Report, _: Report) -> Result<(), Failure> {
    let mark = cx.mark::<u32>();
    let read = mark.map_err(|error| Failure::refused(error.to_string()))?;
    let unread = report.at_most - read.unwrap_or(0);
    *locked(&cx.credit) += unread;
    Ok(())
}

/// A stream only sends its items. Anything that has to be paid for belongs in a
/// step before it, which can be undone.
///
/// It returns the number of lines.
async fn write(_: Cx<App>, report: Report, items: Items<String, u32>) -> Result<u32, Failure> {
    let lines = report.at_most.min(12);
    for line in 1..=lines {
        tokio::time::sleep(Duration::from_millis(50)).await;
        // An error means that nobody is reading any more.
        items.send(format!("{}, line {line}", report.name)).await?;
        if line % PART == 0 {
            items.mark(line).await?;
        }
    }
    Ok(lines)
}

/// The report is complete. Nobody has to wait for this step, and if the process
/// dies now, another one continues with it.
async fn settle(cx: Cx<App>, lines: u32) -> Result<u32, Failure> {
    let report = cx.input::<Report>();
    let report = report.map_err(|error| Failure::refused(error.to_string()))?;
    *locked(&cx.credit) += report.at_most - lines;
    Ok(lines)
}

/// Returns how many credits it cost, one for each line.
fn report() -> StreamWorkflow<App, Report, String, u32> {
    Flow::new("report")
        .step("pay", pay)
        .undo(pay_back)
        .stream("write", write)
        .idle(Duration::from_secs(20))
        .step("settle", settle)
        .build()
}

/// Reads up to this many lines, and returns them and how the report ended.
async fn read(
    client: &Client<MemoryStore>,
    app: App,
    lines: usize,
    mut out: impl Write,
) -> Result<Outcome<u32>, Box<dyn Error>> {
    let runner = Runner::new(client, app, Flows::new().with_stream(report()));
    let local = runner.local();
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));

    let year = Report {
        name: "the year".into(),
        at_most: 20,
    };
    let mut running = local.open(&report(), "r-1", &year).await?;
    for _ in 0..lines {
        let Some(line) = running.next().await else {
            break;
        };
        writeln!(out, "{line}")?;
    }
    if lines < 12 {
        // Dropping `running` has the same effect, but then nobody sees the outcome.
        client.cancel("r-1").await?;
    }
    let outcome = running.outcome().await?;
    drop(stop);
    runner.await??;
    Ok(outcome)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let lines = std::env::args().nth(1).map(|lines| lines.parse());
    let lines = lines.transpose()?.unwrap_or(usize::MAX);
    let credit = Arc::new(Mutex::new(100));
    let app = App {
        credit: credit.clone(),
    };
    let client = Client::new(MemoryStore::new());
    let outcome = read(&client, app, lines, std::io::stdout()).await?;
    let credit = *locked(&credit);
    Ok(writeln!(
        std::io::stdout(),
        "{outcome:?}, {credit} credits left"
    )?)
}
