---
title: Handing out a stream
description: Hand out items one after the other, and settle what was not read
sidebar:
  order: 4
---

A step of a workflow can hand out items one after the other, for example the lines of a report or the words of a
language model. The example is a report that costs one credit a line. Nobody knows before how long it will be, so
the reader pays for twenty lines first, and gets back what was not read.

```sh
cargo run -p example-streaming          # reads all twelve lines
cargo run -p example-streaming -- 7     # leaves after seven
```

The first one leaves 88 of 100 credits: the report has twelve lines. The second one leaves 95, because the
position is written down after every fifth line.

## The step

```rust title="examples/streaming/src/main.rs" items="PART write"
/// How often it is written down how far the reader is. Every time is one write
/// to the journal, and what is read after the last one costs nothing.
const PART: u32 = 5;

/// A stream does nothing but hand out its items: what costs something belongs
/// to a step before it, which can be undone.
///
/// It gives the number of the lines.
async fn write(_: Cx<App>, report: Report, items: Items<String, u32>) -> Result<u32, Failure> {
    let lines = report.at_most.min(12);
    for line in 1..=lines {
        tokio::time::sleep(Duration::from_millis(50)).await;
        // An error says that nobody reads any more.
        items.send(format!("{}, line {line}", report.name)).await?;
        if line % PART == 0 {
            items.mark(line).await?;
        }
    }
    Ok(lines)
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

`cx.mark()` gives the undo the last position, in whatever process it runs.

That is for a stream that breaks off. If the report comes to its end, nothing is undone, and a step after the
stream settles the rest:

```rust title="examples/streaming/src/main.rs" items="settle"
/// The report has its end. Nobody has to wait for this, and if the process dies
/// now, another one goes on with it.
async fn settle(cx: Cx<App>, lines: u32) -> Result<u32, Failure> {
    let report = cx.input::<Report>();
    let report = report.map_err(|error| Failure::refused(error.to_string()))?;
    *locked(&cx.credit) += report.at_most - lines;
    Ok(lines)
}
```

The reader sees the end as soon as the stream step has its result, and does not wait for this step. It is a step
like any other: if the process dies, another one goes on with it.

```rust title="examples/streaming/src/main.rs" items="report"
/// Gives how many credits it cost.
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
        // To drop `running` does the same, but then nobody sees the end.
        client.cancel("r-1").await?;
    }
    let outcome = running.outcome().await?;
    drop(stop);
    runner.await??;
    Ok(outcome)
}
```

`next` gives `None` when nothing more will come. `outcome` waits for the end of the whole execution, and says how
it ended.

| What happens | What becomes of it |
|---|---|
| The stream ends | The execution goes on with the steps after it |
| The reader leaves before that, or somebody cancels | It is cancelled, and the steps before the stream are undone |
| The step is refused, panics or runs out of time | It fails, and the steps before the stream are undone |
| The process dies during the stream | Another runner cancels it and undoes the steps |

A stream is not tried again, because the reader already has what was sent.

## Over HTTP

An [`Sse`](/guides/http/#events-as-they-happen) sends the items to a client, and at the end what became of the execution:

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

If the client goes away, the `Running` is dropped with the rest of the block, so the execution is cancelled. When the
server stops, it goes on to its end, as long as [`finish_within`](/guides/running/) lasts.
