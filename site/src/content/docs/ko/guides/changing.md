---
translates: b4b9ead03a32cada8ed43abf8735e3859dd3fdf6
title: 돌고 있는 것 바꾸기
description: 실행이 기다리는 동안 새 버전을 배포하고, 되돌아가고, 한도를 바로 바꾸고, 새 일을 받지 않게 합니다
sidebar:
  order: 6
---

실행은 몇 주가 걸릴 수 있고, 그동안 프로그램은 바뀝니다. 어떤 변경은 아무것도 필요 없고, 다른 변경에는 무엇을 써야 하는지
설명합니다.

예제는 여행입니다. 어제 프로그램의 버전 1로 예약했고, 돈을 낼 때는 버전 2가 돌고 있습니다.

```sh
cargo run -p example-upgrade
```

```text
book a room in Lisbon
send a fax about the room 7
Ended(Completed("a ticket for the room 7 without insurance"))
```

## 배포할 때 일어나는 일

runner는 자기가 가진 정의로만 이어 갑니다. 옛 프로세스가 도는 동안은 거기에서 시작한 것을 옛 프로세스가, 새로 시작한 것을 새
프로세스가 이어 갑니다. 옛 정의를 가진 프로세스가 하나도 남지 않으면 새 정의가 나머지를 넘겨받습니다.

이미 일어난 일이 새 정의에 맞을 때만 그렇게 합니다. 끝난 단계가 모두 같은 이름으로 남아 있고, 되돌리기가 있던 것은 있고 없던
것은 없어야 합니다. 아직 시작하지 않은 부분은 어떻게 달라도 됩니다.

| 변경 | 필요한 것 |
|---|---|
| 단계 안의 코드, 재시도, 시간 한도 | 없음 |
| 실행이 있는 곳보다 뒤에서 단계를 더하거나 빼거나 바꾼다 | 없음 |
| 그 앞에서 단계를 더하거나 빼거나 이름을 바꾼다 | 새 버전 |
| 입력이나 결과의 타입이 다르거나 뜻이 다르다 | 새 버전 |
| 실행이 있는 곳보다 뒤에 스트림이 있다 | 할 수 없다. 항목을 받을 사람이 없다. 취소하거나, 끝날 때까지 옛 프로세스를 둔다 |

타입을 바꾸고 버전을 그대로 둔 실수는 정의에서 보이지 않습니다. 옛 값을 읽을 수 없으면 실행이 기다립니다. 읽을 수는 있는데 뜻이
다르면 아무도 알아채지 못합니다.

## 새 버전

워크플로에 `version`을 주고, 앞 버전의 실행이 어떻게 이어 가는지 말합니다. 말하지 않은 워크플로는 버전 1입니다.

```rust title="examples/upgrade/src/main.rs" items="trip from_version_1"
/// Version 2 has another type for a booking, another name for the step that
/// makes it, one step more, and one less.
fn trip(attempts: u32) -> Workflow<Office, String, String> {
    Flow::new("trip")
        .version("2")
        .step("reserve", reserve)
        .retry(Retry::attempts(attempts))
        .undo(cancel)
        .step("insure", insure)
        .undo(end_insurance)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .upgrade(from_version_1())
        .build()
}

fn from_version_1() -> Upgrade {
    let insured = false;
    Upgrade::from("1")
        .renamed("book", "reserve")
        .value("book", move |number: u32| Ok(Booking { number, insured }))
        .removed("fax")
        // Trips that are past this step were never insured.
        .inserted("insure", |booking: Booking| Ok(booking))
}
```

버전 1은 이랬습니다.

```rust title="examples/upgrade/src/old.rs" items="trip"
pub(crate) fn trip() -> Workflow<Office, String, String> {
    Flow::new("trip")
        .step("book", book)
        .undo(cancel)
        .step("fax", fax)
        .wait_for(&PAID, DAY)
        .step("ticket", ticket)
        .build()
}
```

- `renamed`와 `removed`는 단계가 전에 가졌던 이름을, `inserted`는 지금 이름을 받습니다. 갈래 안에서는
  `prepare/payment/charge` 같은 주소입니다. 목록의 갈래는 번호 대신 `*`를 써서 `lines/*/pack`이라고 합니다.
- `value`는 끝난 단계의 결과를, `input`은 입력을, `position`은 `repeat_tx`나 스트림이 어디까지 왔는지를 바꿉니다. 되돌리는
  함수도 새 값을 받습니다.
- `inserted`는 그 단계를 이미 지난 실행을 위한 것입니다. 그 실행에서는 한 적이 없는 단계이고 되돌리지도 않습니다. 다른 실행은
  그 단계를 합니다.
- 되돌리기가 있는 단계를 이미 시작한 실행에서는 그 단계를 뺄 수 없습니다. 되돌릴 사람이 없어지기 때문입니다. 어디까지 왔는지
  적은 `repeat_tx`와 스트림, 다른 실행을 기다리는 단계도 그렇습니다. 그 밖의 단계는 일어났는지 모르더라도 뺄 수 있습니다.

함수의 결과는 받은 값에서만 나와야 합니다. 함수가 준 것은 실행을 넘겨받을 때 저널에 한 번 적습니다. 앞의 기록은 그대로 둡니다.

버전 3을 만들 때는 버전 1에서 오는 것을 그대로 두고 버전 2에서 오는 것을 더합니다. 버전 1의 실행은 둘을 차례로 거칩니다. 어떤
버전의 실행이 하나도 남지 않으면 거기에서 오는 것을 지우세요. 남았는지는 아래의 검사가 말해 줍니다.

죽은 것으로 보고 넘겨받은 뒤에 옛 버전의 프로세스에서 답이 돌아오면 적어 두기만 합니다. 그 단계는 사람을 기다립니다.

## 배포하기 전에 검사하기

새 타입은 새 build에만 있으므로 새 build가 답해야 합니다. 실행 파일에 `ranvier::tooling`의 명령을 넣으세요.

```rust title="examples/upgrade/src/main.rs" items="main"
#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    // `plans`, `check` and `prefer`. Everything else is for the program itself.
    let args = std::env::args().skip(1);
    if let Some(code) = tooling::run(args, &flows(), open).await {
        return Ok(code);
    }
    today().await?;
    Ok(ExitCode::SUCCESS)
}
```

| 명령 | |
|---|---|
| `check` | 이 build로 이어 갈 수 없는 실행을 단계와 까닭과 함께 보여 준다. 하나라도 있으면 1로 끝난다. 새 타입으로 값을 읽어 보며, 아무것도 쓰지 않고 단계도 하지 않는다 |
| `check --skip NAME` | 워크플로 하나를 뺀다. 다른 서비스가 돌리는 것일 때 쓴다 |
| `plans` | 정의를 JSON으로 쓴다. 검토할 때 [비교하려는](/ko/guides/terminal/#정의에서-바뀐-것) 것이다. 저장소를 열지 않는다 |
| `prefer NAME` | 되돌아갈 때 쓴다. 아래를 보라 |

첫 새 프로세스를 띄우기 전에, 새 build로 운영 데이터베이스에 `check`를 돌리세요.

맞지 않는 실행도 잃지 않습니다. 행에 까닭이 남고 저널에는 아무것도 쓰지 않으며, 맞는 프로세스가 생기면 이어 갑니다.

## 되돌아가기

앞의 build를 다시 배포하면, 새 build에서 시작한 것은 넘겨받지 않습니다. 옛 코드가 그 값을 이해하는지는 정의의 모양에 보이지
않기 때문입니다. 이런 실행은 새 build나 더 새로운 build가 올 때까지 기다립니다.

옛 코드로 이어 가도 된다는 것을 안다면 `prefer NAME`이나 `client.prefer(&workflow)`로 말하세요. 그때부터 그 정의가 가장 새로운
것입니다. 나중에 새 build를 다시 배포할 때는 그것도 `prefer` 하세요.

## 배포 없이 바꾸기

`runner.handle()`은 도는 runner를 바꿉니다.

```rust title="examples/upgrade/src/main.rs" items="be_patient"
/// The hotels are slow today. For a page of the operators: every process has a
/// runner of its own, so it is called in each of them.
async fn be_patient(handle: &Handle<MemoryStore, Office>) -> Result<(), ReplaceError> {
    handle.replace(&trip(50)).await
}
```

- 단계가 같으면, 지금부터 시작하는 모든 시도에 새 재시도와 새 시간 한도가 적용됩니다. 이미 정해진 다음 시도의 때는 바뀌지
  않습니다.
- 단계가 다르면 배포의 규칙을 따릅니다. 이어 갈 수 없는 실행이 있으면 아무것도 바뀌지 않고, 오류가 무엇이 맞지 않는지
  보여 줍니다.
- `handle.concurrency(n)`은 동시에 도는 실행의 수를 바꿉니다.

이 프로세스에서만, 끝날 때까지만 바뀝니다. 그러나 다른 단계로 이미 이어 간 것이 저절로 돌아오지는 않습니다. 프로세스가 자기
build로 다시 뜨면 그런 실행은 "되돌아가기"에서처럼 기다립니다. 그 전에 새 정의를 배포하거나, 옛 정의를 `prefer` 하세요.

## 새 일을 받지 않기

저장소에는 mode가 있습니다. 모든 프로세스가 이것을 봅니다. 실행을 시작하기만 하는 프로세스도, 옛 build의 프로세스도 그렇습니다.

```rust title="examples/upgrade/src/tests.rs" items="a_store_that_takes_nothing_new"
#[tokio::test(start_paused = true)]
async fn a_store_that_takes_nothing_new() {
    let (client, office) = (Client::new(MemoryStore::new()), Office::default());
    runs(&client, &office).await;
    let rome = "Rome".to_owned();
    client.start(&trip(3), "t-1", &rome).await.unwrap();

    let why = "moving to another database";
    client.set_mode(Mode::Draining, why).await.unwrap();
    let refused = client.start(&trip(3), "t-2", &rome).await;
    assert_eq!(refused, Err(StartError::NotAccepting));

    // The trip that is there goes on to its end.
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}
```

| mode | 시작 | 이미 있는 것 |
|---|---|---|
| `Open` | 된다 | 이어 간다 |
| `Draining` | `StartError::NotAccepting` | 단계가 시작하는 실행까지 포함해서 끝까지 간다 |
| `Stopped` | `StartError::NotAccepting` | 단계도 되돌리기도 시작하지 않는다. 답과 신호와 요청은 적는다 |

`set_mode`가 돌아왔을 때는 그 전에 받아들인 시작이 모두 표에 있고, 더 오는 것이 없습니다. 그러므로 `Draining`인 저장소는 이것이
0일 때 비었습니다.

```sql
SELECT count(*) FROM app_execution WHERE ended_at IS NULL;
```

알아 둘 것이 둘 있습니다.

- 단계가 `client.start`로 시작하는 것은 받습니다. 그렇지 않으면 있는 실행이 끝나지 못할 수 있습니다. 단계가 spawn한 task는 그
  단계로 치지 않습니다.
- 자기를 다시 시작하는 워크플로가 있으면 저장소가 비지 않습니다. 취소하세요.

`start_in`은 여러분의 트랜잭션이 끝나기를 기다립니다. 너무 오래 열려 있는 트랜잭션이 있으면 `set_mode`는 `ActError::Busy`를 주고,
아무것도 바뀌지 않습니다.

## 백업을 되살린 뒤

되살린 데이터베이스의 저널은 백업한 때에서 끝납니다. 그 뒤에 일어난 일은 저널에 없고, runner는 그것을 바로 다시 하려고 합니다.
카드에서 돈을 두 번 받는 것처럼요. 그러니 어떤 프로세스든 띄우기 전에 저장소를 세우세요.

```sql
UPDATE app_format
SET mode = 'stopped', mode_reason = 'restored', mode_at = now(), mode_by = NULL;
```

[일정](/ko/guides/schedules/)도 함께 뒤로 갔습니다. 백업 뒤에 왔어야 할 것은, 이미 한 것이라도, 저장소가 열리자마자 시작합니다.
모두 세우세요.

```sql
UPDATE app_schedule SET held = true, held_reason = 'restored', held_by = NULL;
```

그다음에 프로그램을 띄웁니다. 아무것도 돌리지 않습니다. 백업 뒤에 더 갔을 수 있는 실행은 이것입니다.

```sql
SELECT id, workflow, state, step, updated_at FROM app_execution
WHERE ended_at IS NULL ORDER BY updated_at DESC;
```

결제사나 택배사 같은 다른 시스템의 기록과 맞춰 보세요. idempotency key는 전과 같으므로, 그것을 받는 시스템은 아무것도 두 번 하지
않습니다. 이런 실행은 이어 가도 됩니다.

백업 뒤에 시작한 것은 아예 없습니다. 아무도 이어 가지 않고 아무도 되돌리지 않습니다. 어느 실행의 것도 아닌 결제를 찾아 손으로
돌려주세요. 단계가 다른 시스템에 실행의 id를 알려 주었다면 쉽습니다. 누가 같은 것을 다시 요청하면 다른 key로 새로 시작합니다.

백업 뒤에 온 신호도 없습니다. 저장소가 서 있는 동안 다시 보낼 수 있습니다.

일어난 단계를 저널이 모르고, 다시 하면 안 되는 것이라면 `client.cancel(id)`로 실행을 취소하세요. 저널에 있는 것은 되돌립니다.
그 단계 하나는 손으로 되돌리세요.

그다음에 `client.set_mode(Mode::Open, "compared with the bank")`로 저장소를 열고, `client.release_schedule(name)`으로 일정을 하나씩
풀어 줍니다. 일정은 다음 때부터 갑니다. 놓쳤고 아직 하지 않은 것은 손으로 시작합니다.
