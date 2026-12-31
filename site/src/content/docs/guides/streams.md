---
title: Streaming results
description: Send items from a workflow step one at a time, and refund what the reader did not read
---

A workflow step can stream items one at a time, such as the lines of a report or the tokens of a language model. In
the example, a report costs one credit per line. Its length is not known in advance, so the reader pays for 20 lines
up front and gets a refund for the lines it did not read.

```sh
cargo run -p example-streaming          # reads all twelve lines
cargo run -p example-streaming -- 7     # disconnects after seven
```

The first run leaves 88 of 100 credits, because the report has 12 lines. The second run stops after 7 lines and leaves
95 credits: progress is saved after every fifth line, so the reader pays for the 5 lines up to the last saved position.

## The step

```rust title="examples/streaming/src/main.rs" items="PART write"
/// How often the position of the reader is saved. Each time is one write to the
/// journal, and what is read after the last one costs nothing.
const PART: u32 = 5;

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
```

- `send` waits when the reader is slow. Up to 64 unread items are buffered, or as many as `buffer` sets. If the
  reader is gone, `send` returns an error, and `?` ends the step.
- `mark` saves the reader's position once the reader has received every item sent before it. Each mark is one write
  to the journal. The items themselves are not stored in the journal.

## What it costs

Put anything that costs money in a step before the stream, because that step can have an undo:

```rust title="examples/streaming/src/main.rs" items="pay pay_back"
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
```

In the undo, `cx.mark()` returns the last saved position, no matter which process runs the undo.

The undo runs only when the stream is cut off. If the report reaches its end, nothing is undone, and a step after the
stream refunds the rest:

```rust title="examples/streaming/src/main.rs" items="settle"
/// The report is complete. Nobody has to wait for this step, and if the process
/// dies now, another one continues with it.
async fn settle(cx: Cx<App>, lines: u32) -> Result<u32, Failure> {
    let report = cx.input::<Report>();
    let report = report.map_err(|error| Failure::refused(error.to_string()))?;
    *locked(&cx.credit) += report.at_most - lines;
    Ok(lines)
}
```

The reader sees the end of the stream as soon as the stream step returns its result, without waiting for `settle`.
`settle` is an ordinary step: if the process dies, another runner continues it.

```rust title="examples/streaming/src/main.rs" items="report"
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
```

`idle` is the longest time the step may take to send the next item. Time spent waiting for a slow reader does not
count.

## Reading

`local.open` starts the execution and returns a handle for reading its items. A stream can only be read in the
process that runs it.

```rust title="examples/streaming/src/main.rs" items="read"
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
```

`next` returns `None` when no more items will come. `outcome` waits until the whole execution, including the steps
after the stream, has ended, and returns how it ended.

| Event | Result |
|---|---|
| The stream ends | The execution continues with the steps after the stream |
| The reader stops reading before the end, or someone cancels the execution | The execution is cancelled, and the steps before the stream are undone |
| The stream step is refused, panics, or times out | The execution fails, and the steps before the stream are undone |
| The process dies during the stream | Another runner cancels the execution and undoes the steps before the stream |

A stream step is never retried, because the reader already has the items that were sent.

## Over HTTP

An [`Sse`](/guides/http/#server-sent-events) response sends the items to the client, followed by the outcome of the
execution:

```rust title="crates/ranvier/src/service/tests.rs" items="stream"
async fn stream(State(api): State<Api>) -> Sse<u64> {
    let mut running = api.local.open(&counts(), "counts", &6).await.unwrap();
    Sse::new(async move |events| {
        while let Some(item) = running.next().await {
            events.send(Event::new(item)).await;
        }
        let outcome = running.outcome().await.unwrap();
        let Outcome::Ended(End::Completed(count)) = outcome else {
            return;
        };
        events.send(Event::new(count).name("end")).await;
    })
}
```

If the client disconnects, the block is dropped together with its `Running` handle, and the execution is cancelled.
When the server shuts down, the stream keeps running until it ends or the [`finish_within`](/guides/running/) grace
period runs out.
