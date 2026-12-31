---
translates: ece8c59de23c2fc45757f4035936c14958af92e4
title: 워크플로 안전하게 변경하기
description: 실행이 기다리는 동안 새 워크플로 버전을 배포하고, 롤백하고, 배포 없이 한도를 바꾸고, 저장소가 새 실행을 받지 않게 합니다
---

실행은 몇 주씩 걸릴 수 있고, 그동안 프로그램은 바뀝니다. 이 가이드는 따로 할 일이 없는 변경과, 코드를 더 작성해야 하는 변경을
설명합니다.

예제는 여행 예약입니다. 어제 워크플로의 버전 1로 예약했고, 결제는 버전 2를 배포한 뒤에 이루어집니다.

```sh
cargo run -p example-upgrade
```

```text
book a room in Lisbon
send a fax about the room 7
Ended(Completed("a ticket for the room 7 without insurance"))
```

## 배포할 때 일어나는 일

러너(`Runner`)는 자기가 가진 워크플로 정의의 실행만 이어 갑니다. 구버전 프로세스가 실행 중인 동안에는 구버전 정의로 시작한
실행을 구버전 프로세스가 맡고, 새 실행은 새 프로세스가 맡습니다. 구버전 정의를 가진 프로세스가 하나도 남지 않으면 새 프로세스가
남은 실행을 넘겨받습니다.

단, 실행의 이력이 새 정의에 맞을 때만 넘겨받습니다. 끝난 단계가 모두 같은 이름으로 남아 있어야 하고, 되돌리기가 있던 단계에는
여전히 있어야 하고, 없던 단계에는 여전히 없어야 합니다. 아직 시작하지 않은 단계는 얼마든지 바꿔도 됩니다.

| 변경 | 필요한 것 |
|---|---|
| 단계 안의 코드, 재시도, 타임아웃 변경 | 없음 |
| 실행이 도달한 지점보다 뒤의 단계 추가, 삭제, 변경 | 없음 |
| 그 지점보다 앞의 단계 추가, 삭제, 이름 변경 | 새 버전 |
| 입력이나 결과의 타입 변경, 또는 값의 의미 변경 | 새 버전 |
| 실행이 도달한 지점보다 뒤의 스트림 | 불가능. 항목을 받을 읽는 쪽이 없음. 실행을 취소하거나, 실행이 끝날 때까지 구버전 프로세스를 유지 |

타입을 바꾸고 버전은 그대로 둔 실수는 정의만 봐서는 드러나지 않습니다. 기존 값을 역직렬화할 수 없으면 실행이 기다립니다.
역직렬화는 되지만 의미가 달라졌다면 아무도 알아채지 못합니다.

## 새 버전 배포하기

워크플로에 `version`을 지정하고, 이전 버전의 실행이 어떻게 이어 갈지 `Upgrade`로 정합니다. `version`이 없는 워크플로는 버전
1입니다.

```rust title="examples/upgrade/src/main.rs" items="trip from_version_1"
/// Version 2 changes the type of a booking, renames the step that makes it,
/// adds one step, and removes another.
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
        // Trips that were already past this step were never insured.
        .inserted("insure", |booking: Booking| Ok(booking))
}
```

비교해 보면, 버전 1은 다음과 같았습니다.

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

- `renamed`와 `removed`는 단계의 이전 이름을, `inserted`는 새 이름을 받습니다. 분기(lane) 안의 단계는
  `prepare/payment/charge`처럼 경로로 적습니다. 목록 항목마다 생기는 분기는 인덱스 대신 `*`를 써서 `lines/*/pack`으로 적습니다.
- `value`는 끝난 단계의 결과를, `input`은 입력을, `position`은 `repeat_tx`나 스트림이 저장한 진행 위치를 변환합니다. 되돌리기
  함수도 변환된 값을 받습니다.
- `inserted`는 새 단계를 이미 지나간 실행을 위한 것입니다. 이런 실행에서 그 단계는 주어진 값으로 끝난 것으로 칩니다. 실제로
  실행된 적이 없으므로 되돌리지도 않습니다. 아직 그 단계에 이르지 않은 실행은 단계를 그대로 실행합니다.
- 되돌리기가 있는 단계를 이미 시작한 실행에서는 그 단계를 뺄 수 없습니다. 빼면 더는 되돌릴 수 없기 때문입니다. 진행 위치를
  저장한 `repeat_tx`와 스트림, 다른 실행을 기다리는 단계도 마찬가지입니다. 그 밖의 단계는 실행되었는지 알 수 없더라도 뺄 수
  있습니다.

업그레이드 함수의 결과는 받은 값에만 의존해야 합니다. 함수가 반환한 값은 실행을 넘겨받을 때 저널에 한 번 기록되며, 그 전의
기록은 그대로 남습니다.

버전 3을 만들 때는 버전 1에서 오는 업그레이드를 그대로 두고 버전 2에서 오는 업그레이드를 추가합니다. 버전 1의 실행은 둘을
차례로 거칩니다. 어떤 버전의 실행이 하나도 남지 않으면 그 버전의 업그레이드를 삭제하세요. 남은 실행이 있는지는 아래의 검사로 알 수
있습니다.

구버전 프로세스를 죽은 것으로 보고 실행을 넘겨받은 뒤에 그 프로세스가 결과를 보내오면, 기록만 하고 반영하지 않습니다. 그 단계는
운영자를 기다립니다.

## 배포하기 전에 검사하기

새 타입은 새 빌드에만 있으므로 검사도 새 빌드로 해야 합니다. 실행 파일에 `ranvier::tooling`의 명령을 넣으세요.

```rust title="examples/upgrade/src/main.rs" items="main"
#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    // Handles `plans`, `check`, and `prefer`. All other arguments are for the program itself.
    let args = std::env::args().skip(1);
    if let Some(code) = tooling::run(args, &flows(), open).await {
        return Ok(code);
    }
    today().await?;
    Ok(ExitCode::SUCCESS)
}
```

| 명령 | 설명 |
|---|---|
| `check` | 이 빌드로 이어 갈 수 없는 실행을 단계, 사유와 함께 보여 줍니다. 하나라도 있으면 종료 코드 1로 끝납니다. 새 타입으로 값을 역직렬화해 볼 뿐, 아무것도 쓰지 않고 단계도 실행하지 않습니다 |
| `check --skip NAME` | 워크플로 하나를 검사에서 뺍니다. 다른 서비스가 실행하는 워크플로가 그런 예입니다 |
| `plans` | 정의를 JSON으로 출력합니다. 코드 리뷰에서 [비교할](/ko/guides/terminal/#워크플로-정의-비교하기) 때 씁니다. 저장소를 열지 않습니다 |
| `prefer NAME` | 롤백할 때 씁니다. 아래를 참고하세요 |

첫 번째 새 프로세스를 띄우기 전에, 새 빌드로 운영 데이터베이스에 대해 `check`를 실행하세요.

맞지 않는 실행도 사라지지 않습니다. 실행의 행에 사유가 기록되고 저널에는 아무것도 쓰지 않으며, 맞는 정의를 가진 프로세스가 뜨면
이어서 실행됩니다.

## 롤백하기

이전 빌드를 다시 배포해도, 새 빌드에서 시작한 실행은 넘겨받지 않습니다. 구버전 코드가 그 값을 이해하는지는 정의의 모양만으로 알
수 없기 때문입니다. 이런 실행은 새 빌드나 그보다 더 새로운 빌드가 다시 뜰 때까지 기다립니다.

구버전 코드로 이어 가도 된다는 것을 안다면 `prefer NAME`이나 `client.prefer(&workflow)`로 그 정의를 지정하세요. 그때부터 그
정의가 가장 최신 정의로 취급됩니다. 나중에 새 빌드를 다시 배포할 때는 그 빌드에 대해서도 `prefer`를 실행하세요.

## 배포 없이 러너 바꾸기

`runner.handle()`을 쓰면 실행 중인 러너를 배포 없이 바꿀 수 있습니다.

```rust title="examples/upgrade/src/main.rs" items="be_patient"
/// The hotels are slow today. An admin page for operators would call this. Every
/// process has its own runner, so call it in each of them.
async fn be_patient(handle: &Handle<MemoryStore, Office>) -> Result<(), ReplaceError> {
    handle.replace(&trip(50)).await
}
```

- 단계가 같으면, 지금부터 시작하는 모든 시도에 새 재시도 설정과 타임아웃이 적용됩니다. 이미 예약된 재시도의 시각은 바뀌지
  않습니다.
- 단계가 다르면 배포와 같은 규칙을 따릅니다. 이어 갈 수 없는 실행이 하나라도 있으면 아무것도 바뀌지 않고, 오류에 맞지 않는
  실행의 목록이 담깁니다.
- `handle.concurrency(n)`은 동시에 돌리는 실행의 수를 바꿉니다.

이 변경은 이 프로세스에만, 프로세스가 끝날 때까지만 적용됩니다. 그러나 새 단계로 이미 진행한 실행은 저절로 원래대로 돌아가지
않습니다. 프로세스가 원래 빌드로 다시 뜨면 그런 실행은 "롤백하기"에서 설명한 것처럼 기다립니다. 그 전에 새 정의를 배포하거나,
기존 정의에 `prefer`를 실행하세요.

## 새 실행 받지 않기

저장소에는 모드(`Mode`)가 있습니다. 실행을 시작하기만 하는 프로세스와 구버전 빌드의 프로세스를 포함해 모든 프로세스가 이 모드를
봅니다.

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

    // The trip that is already there runs to its end.
    client.signal("t-1", &PAID, &120).await.unwrap();
    let outcome = client.wait(&trip(3), "t-1").await.unwrap();
    assert!(matches!(outcome, Outcome::Ended(End::Completed(_))));
}
```

| 모드 | 새 실행 | 기존 실행 |
|---|---|---|
| `Open` | 받음 | 계속 진행 |
| `Draining` | `StartError::NotAccepting`으로 거절 | 단계가 시작하는 실행까지 포함해 끝까지 진행 |
| `Stopped` | `StartError::NotAccepting`으로 거절 | 단계도 되돌리기도 시작하지 않음. 진행 중인 시도의 결과, 시그널, 요청은 기록함 |

`set_mode`가 반환되면 그 전에 받아들인 실행은 모두 테이블에 기록되어 있고, 더는 새 실행이 시작되지 않습니다. 따라서 `Draining`인
저장소는 이 쿼리가 0을 반환할 때 비어 있습니다.

```sql
SELECT count(*) FROM app_execution WHERE ended_at IS NULL;
```

알아 둘 것이 두 가지 있습니다.

- 단계가 `client.start`로 시작하는 실행은 계속 받습니다. 그렇지 않으면 기존 실행이 끝나지 못할 수 있기 때문입니다. 단계가
  spawn한 태스크는 그 단계로 치지 않으므로, 태스크에서 시작하는 실행은 거절됩니다.
- 자기 자신을 다시 시작하는 워크플로가 있으면 저장소가 끝내 비지 않습니다. 그런 실행은 취소하세요.

`set_mode`는 `start_in`으로 실행을 시작한 트랜잭션이 끝나기를 기다립니다. 그런 트랜잭션이 너무 오래 열려 있으면 `set_mode`는
`ActError::Busy`를 반환하고, 모드는 바뀌지 않습니다.

## 백업을 복구한 뒤

복구한 데이터베이스의 저널은 백업 시점에서 끝납니다. 그 뒤에 일어난 일은 저널에 없으므로, 러너는 그 일을 곧바로 다시 하려고
합니다. 예를 들어 카드에서 두 번 결제할 수 있습니다. 그러므로 어떤 프로세스든 띄우기 전에 저장소를 중지하세요.

```sql
UPDATE app_format
SET mode = 'stopped', mode_reason = 'restored', mode_at = now(), mode_by = NULL;
```

[스케줄](/ko/guides/schedules/)도 백업 시점으로 돌아갔습니다. 백업 이후의 예정된 시각은 이미 실행된 것이라도 저장소가 열리자마자
시작됩니다. 모든 스케줄을 보류하세요.

```sql
UPDATE app_schedule SET held = true, held_reason = 'restored', held_by = NULL;
```

그다음에 프로그램을 띄웁니다. 저장소가 중지되어 있으므로 아무것도 실행하지 않습니다. 백업 뒤에 더 진행되었을 수 있는 실행은
다음 쿼리로 찾습니다.

```sql
SELECT id, workflow, state, step, updated_at FROM app_execution
WHERE ended_at IS NULL ORDER BY updated_at DESC;
```

결제사나 택배사 같은 다른 시스템의 기록과 대조하세요. 단계는 전과 같은 멱등성 키를 쓰므로, 멱등성 키를 지원하는 시스템은 같은
일을 두 번 하지 않습니다. 이런 실행은 이어 가도 됩니다.

백업 뒤에 시작한 실행은 아예 남아 있지 않습니다. 이어서 실행되지도, 되돌려지지도 않습니다. 어느 실행에도 속하지 않는 결제를 찾아
직접 환불하세요. 단계가 다른 시스템에 실행 ID를 보내 두었다면 쉽게 찾을 수 있습니다. 누군가 같은 요청을 다시 보내면 새 키로 처음부터
시작합니다.

백업 뒤에 도착한 시그널도 사라졌습니다. 저장소가 중지된 동안 다시 보낼 수 있습니다.

실행된 단계가 저널에 없고 다시 실행하면 안 되는 단계라면, `client.cancel(id)`로 실행을 취소하세요. 저널에 기록된 단계는
되돌려집니다. 기록되지 않은 그 단계 하나는 직접 되돌리세요.

그다음에 `client.set_mode(Mode::Open, "compared with the bank")`로 저장소를 열고, `client.release_schedule(name)`으로 스케줄의
보류를 하나씩 풉니다. 스케줄은 다음 예정 시각부터 실행됩니다. 놓친 실행 가운데 아직 하지 않은 것은 직접 시작하세요.
