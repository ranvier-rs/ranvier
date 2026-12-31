---
translates: 5af791fe8396d5cd0e0b063feebb84e65e7cd9d5
title: 결과 스트리밍하기
description: 워크플로 단계에서 항목을 하나씩 보내고, 읽지 않은 만큼 환불합니다
---

워크플로 단계는 보고서의 줄이나 언어 모델의 토큰처럼 항목을 하나씩 스트리밍할 수 있습니다. 예제의 보고서는 한 줄에 1크레딧입니다.
보고서가 몇 줄일지 미리 알 수 없으므로, 읽는 쪽이 먼저 20줄 값을 내고 읽지 않은 줄만큼 환불받습니다.

```sh
cargo run -p example-streaming          # 열두 줄을 모두 읽음
cargo run -p example-streaming -- 7     # 일곱 줄을 읽고 연결을 끊음
```

첫 번째 실행은 보고서가 12줄이므로 100크레딧 가운데 88크레딧이 남습니다. 두 번째 실행은 7줄을 읽고 멈추며, 95크레딧이 남습니다.
진행 위치를 5줄마다 저장하므로 마지막으로 저장한 위치인 5줄까지만 값을 내기 때문입니다.

## 스트림 단계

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

- `send`는 읽는 쪽이 느리면 기다립니다. 아직 읽지 않은 항목은 64개까지 버퍼에 쌓이며, 이 크기는 `buffer`로 바꿀 수 있습니다.
  읽는 쪽이 사라지면 `send`가 오류를 반환하고, `?`가 단계를 끝냅니다.
- `mark`는 읽는 쪽이 그 앞의 항목을 모두 받은 뒤에 읽은 위치를 저장합니다. `mark` 한 번이 저널 쓰기 한 번입니다. 항목 자체는
  저널에 저장하지 않습니다.

## 비용 처리

돈이 드는 일은 스트림 앞의 단계에 두세요. 그 단계에는 되돌리기(`undo`)를 붙일 수 있습니다.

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

되돌리기 함수에서 `cx.mark()`는 마지막으로 저장한 위치를 반환합니다. 되돌리기를 어느 프로세스가 실행하든 마찬가지입니다.

되돌리기는 스트림이 도중에 끊겼을 때만 실행됩니다. 보고서가 끝까지 나가면 아무것도 되돌리지 않고, 스트림 뒤의 단계가 남은 금액을
환불합니다.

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

읽는 쪽은 스트림 단계가 결과를 반환하는 즉시 스트림의 끝을 확인하며, `settle`을 기다리지 않습니다. `settle`은 일반 단계이므로
프로세스가 죽으면 다른 러너(`Runner`)가 이어서 실행합니다.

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

`idle`은 단계가 다음 항목을 보내기까지 허용하는 가장 긴 시간입니다. 읽는 쪽이 느려서 기다리는 시간은 여기에 들어가지 않습니다.

## 스트림 읽기

`local.open`은 실행을 시작하고 항목을 읽을 핸들을 반환합니다. 스트림은 그 실행을 돌리는 프로세스 안에서만 읽을 수 있습니다.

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

더 올 항목이 없으면 `next`는 `None`을 반환합니다. `outcome`은 스트림 뒤의 단계까지 포함해 실행 전체가 끝나기를 기다린 뒤, 실행이
어떻게 끝났는지 반환합니다.

| 상황 | 결과 |
|---|---|
| 스트림이 끝남 | 실행이 스트림 뒤의 단계로 이어짐 |
| 끝나기 전에 읽는 쪽이 읽기를 그만두거나 누군가 실행을 취소함 | 실행이 취소되고, 스트림 앞의 단계를 되돌림 |
| 스트림 단계가 거절되거나, panic이 나거나, 타임아웃됨 | 실행이 실패하고, 스트림 앞의 단계를 되돌림 |
| 스트림 도중에 프로세스가 죽음 | 다른 러너가 실행을 취소하고 스트림 앞의 단계를 되돌림 |

스트림 단계는 재시도하지 않습니다. 이미 보낸 항목은 읽는 쪽이 받았기 때문입니다.

## HTTP로 보내기

[`Sse`](/ko/guides/http/#서버-전송-이벤트sse) 응답은 항목을 클라이언트에 보낸 뒤, 마지막에 실행의 결과를 보냅니다.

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

클라이언트의 연결이 끊기면 블록이 `Running` 핸들과 함께 drop되고, 실행이 취소됩니다. 서버를 종료할 때는 스트림이 끝나거나
[`finish_within`](/ko/guides/running/)의 유예 시간이 다할 때까지 계속 보냅니다.
