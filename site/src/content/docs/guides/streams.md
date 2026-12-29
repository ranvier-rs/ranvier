---
title: Handing out a stream
description: Hand out items one after the other, and settle what was not read
sidebar:
  order: 3
---

The last step of a workflow can hand out items one after the other, for example the lines of a report or the
words of a language model. The example is a report that costs one credit a line. All of it is paid first; what
was not read is paid back.

```sh
cargo run -p example-streaming          # reads all twelve lines
cargo run -p example-streaming -- 7     # leaves after seven
```

The first one leaves 88 of 100 credits. The second one leaves 95, because the position is written down after
every fifth line.

## The step

```rust title="examples/streaming/src/main.rs" items="PART write"
/// How often it is written down how far the reader is. Every time is one write
/// to the journal, and what is read after the last one costs nothing.
const PART: u32 = 5;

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
```

- `send` waits if the reader is slow: at most 64 items wait for it, or as many as `buffer` says. It is an error
  if nobody reads any more, and `?` ends the step.
- `mark` writes down how far the reader is, after they have taken every item before it. Every mark is one write
  to the journal; the items themselves are not in the journal.

## What it costs

What costs something belongs to a step before the stream, because that can be undone:

```rust title="examples/streaming/src/main.rs" items="pay pay_back"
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
```

`cx.mark()` gives the undo the last position, in whatever process it runs.

```rust title="examples/streaming/src/main.rs" items="report"
fn report() -> StreamWorkflow<App, Report, String, ()> {
    Flow::new("report")
        .step("pay", pay)
        .undo(pay_back)
        .stream("write", write)
        .idle(Duration::from_secs(20))
}
```

`idle` is the longest time until the next item. The time in which the step waits for the reader does not count.

## Reading

`local.open` starts it and gives the reader. A stream is read in the process that runs it.

```rust title="examples/streaming/src/main.rs" items="read"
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
```

`next` gives `None` when nothing more will come, and `outcome` says how it ended.

| What happens | What becomes of it |
|---|---|
| The step ends | The execution is completed. Nothing is undone |
| The reader leaves, or somebody cancels | It is cancelled, and the steps before the stream are undone |
| The step is refused, panics or runs out of time | It fails, and the steps before the stream are undone |
| The process dies | Another runner cancels it and undoes the steps |

A stream is not tried again, because the reader already has what was sent.
