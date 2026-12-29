---
translates: 7ebfa5f3f47dbdf72ecafb3164f345624724c56b
title: 스트림 내보내기
description: 항목을 하나씩 내보내고, 읽지 않은 것을 정산합니다
sidebar:
  order: 4
---

워크플로의 단계는 항목을 하나씩 내보낼 수 있습니다. 보고서의 줄이나 언어 모델의 낱말이 그렇습니다. 예제는 한 줄에 크레딧 하나를
내는 보고서입니다. 몇 줄이 될지 미리 알 수 없으므로 읽는 사람은 먼저 스무 줄 값을 내고, 읽지 않은 만큼 돌려받습니다.

```sh
cargo run -p example-streaming          # 열두 줄을 모두 읽는다
cargo run -p example-streaming -- 7     # 일곱 줄을 읽고 떠난다
```

첫째 것은 크레딧 100 가운데 88을 남깁니다. 보고서가 열두 줄이기 때문입니다. 둘째 것은 95를 남깁니다. 다섯 줄마다 위치를 적기
때문입니다.

## 내보내는 단계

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

- `send`는 읽는 쪽이 느리면 기다립니다. 밀려 있는 항목은 64개까지이고, `buffer`로 바꿀 수 있습니다. 읽는 사람이 없으면
  오류이고, `?`가 단계를 끝냅니다.
- `mark`는 읽는 쪽이 앞의 항목을 모두 받아 간 뒤에 어디까지 읽었는지 적습니다. 한 번에 저널에 한 번 씁니다. 항목 자체는 저널에
  없습니다.

## 드는 비용

값이 드는 일은 스트림 앞의 단계에 둡니다. 그래야 되돌릴 수 있습니다.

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

되돌리는 함수는 `cx.mark()`로 마지막 위치를 압니다. 어느 프로세스에서 돌든 그렇습니다.

이것은 스트림이 도중에 끊겼을 때의 일입니다. 보고서가 끝까지 나가면 되돌리는 것이 없고, 스트림 뒤의 단계가 나머지를
정산합니다.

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

읽는 사람은 스트림 단계의 결과가 나오면 바로 끝을 보고, 이 단계를 기다리지 않습니다. 이 단계도 다른 단계와 같습니다. 프로세스가
죽으면 다른 것이 이어서 합니다.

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

`idle`은 다음 항목까지의 가장 긴 시간입니다. 단계가 읽는 쪽을 기다리는 시간은 세지 않습니다.

## 읽기

`local.open`이 실행을 시작하고 읽는 쪽을 줍니다. 스트림은 돌리는 프로세스에서 읽습니다.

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

더 올 것이 없으면 `next`는 `None`을 줍니다. `outcome`은 실행 전체가 끝나기를 기다려 어떻게 끝났는지 알려 줍니다.

| 일어난 일 | 그다음 |
|---|---|
| 스트림이 끝났다 | 실행이 뒤의 단계로 이어 간다 |
| 그 전에 읽는 사람이 떠났거나 누가 취소했다 | 취소되고, 스트림 앞의 단계를 되돌린다 |
| 단계가 거절되었거나 panic이 났거나 시간이 넘었다 | 실패하고, 스트림 앞의 단계를 되돌린다 |
| 스트림 도중에 프로세스가 죽었다 | 다른 runner가 취소하고 단계를 되돌린다 |

스트림은 다시 하지 않습니다. 보낸 것을 읽는 사람이 이미 가지고 있기 때문입니다.

## HTTP로 보내기

[`Sse`](/ko/guides/http/#일어나는-대로-보내기)는 항목을 클라이언트에 보내고, 끝에 실행이 어떻게 되었는지를 보냅니다.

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

클라이언트가 떠나면 `Running`이 블록의 나머지와 함께 버려지고, 실행은 취소됩니다. 서버를 내릴 때는
[`finish_within`](/ko/guides/running/)이 허락하는 동안 끝까지 나갑니다.
