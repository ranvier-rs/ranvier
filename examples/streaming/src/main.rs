//! A report that comes line by line, and costs one credit a line. All of it is
//! paid first. What was not read is paid back, whether the reader leaves, the
//! report breaks off or the process dies.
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
    lines: u32,
}

/// How often it is written down how far the reader is. Every time is one write
/// to the journal, and what is read after the last one costs nothing.
const PART: u32 = 5;

async fn pay(cx: Cx<App>, report: Report) -> Result<Report, Failure> {
    let mut credit = locked(&cx.credit);
    match credit.checked_sub(report.lines) {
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
    let unread = report.lines - read.unwrap_or(0);
    *locked(&cx.credit) += unread;
    Ok(())
}

/// A stream does nothing but hand out its items: what costs something belongs
/// to a step before it, which can be undone.
async fn write(_: Cx<App>, report: Report, items: Items<String, u32>) -> Result<(), Failure> {
    for line in 1..=report.lines {
        tokio::time::sleep(Duration::from_millis(50)).await;
        // An error says that nobody reads any more.
        items.send(format!("{}, line {line}", report.name)).await?;
        if line % PART == 0 {
            items.mark(line).await?;
        }
    }
    Ok(())
}

fn report() -> StreamWorkflow<App, Report, String, ()> {
    Flow::new("report")
        .step("pay", pay)
        .undo(pay_back)
        .stream("write", write)
        .idle(Duration::from_secs(20))
}

/// Reads so many lines, and gives them and how the report ended.
async fn read(
    client: &Client<MemoryStore>,
    app: App,
    lines: usize,
    mut out: impl Write,
) -> Result<Outcome<()>, Box<dyn Error>> {
    let runner = Runner::new(client, app, Flows::new().with_stream(report()));
    let local = runner.local();
    let (stop, stopped) = oneshot::channel::<()>();
    let runner = tokio::spawn(runner.run(async { _ = stopped.await }));

    let year = Report {
        name: "the year".into(),
        lines: 12,
    };
    let mut running = local.open(&report(), "r-1", &year).await?;
    for _ in 0..lines {
        let Some(line) = running.next().await else {
            break;
        };
        writeln!(out, "{line}")?;
    }
    if lines < 12 {
        // To drop `running` does the same, but then nobody sees the end.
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
