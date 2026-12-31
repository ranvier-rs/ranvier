---
translates: dcb7ffd17193cbf1957bb90b9514f90879851816
title: 저널 데이터 암호화하기
description: 저널의 값을 암호화하고, 키를 교체하고, 키를 지워 데이터를 삭제합니다
---

저널에는 모든 실행의 입력과 모든 단계의 결과가 저장됩니다. 다른 프로세스가 그 실행을 이어서 진행할 수 있어야 하기 때문입니다.
이 값에 개인정보나 금융 정보가 들어 있다면 암호화하세요. 그러면 데이터베이스와 백업에는 키 없이 읽을 수 있는 값이 남지 않고,
키는 여러분의 프로세스에만 있게 됩니다.

[급여 예제](/ko/guides/people/)처럼 저장소에 `Keyring`을 설정합니다. `ranvier` 크레이트의 Cargo feature `encrypt`가 필요합니다.

```rust title="examples/payroll/src/main.rs" items="store"
/// Only a process with the key can read an amount. A caller that forgets to name
/// the company gets an error, not the data of all companies.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}
```

키는 무작위 32바이트입니다. 다른 시크릿과 같은 곳에 보관하고, 다른 곳에 백업도 하나 두세요. 키를 잃으면 값도 잃습니다.
저장소를 쓰는 모든 프로세스에 키가 있어야 합니다.

## 암호화되는 것

| 암호화됨 | 평문으로 저장됨 |
|---|---|
| 실행의 입력과 단계의 결과 | 실행 ID, 워크플로 이름, 단계 이름 |
| 시그널의 응답 | 상태, 시각, 사유 |
| `mark`로 저장한 스트림 위치 | 누가 했는지와 그 사람의 테넌트, 역할, 클레임 |
| 운영자가 단계의 결과로 입력한 값 | 키 이름 |

그러니 실행 ID나 실패 사유에 시크릿을 넣지 마세요. Ranvier는 자신의 저널만 암호화합니다. 단계가 다른 곳에 쓰는 데이터는 같은
데이터베이스의 다른 테이블이더라도 그 단계가 직접 보호해야 합니다.

암호화된 값은 처음 기록된 자리에서만 복호화됩니다. 데이터베이스에 쓸 수 있는 사람이라도 한 실행에 다른 실행의 결과를 끼워
넣을 수 없습니다.

## 키 교체하기

실행은 끝날 때까지 처음 받은 키를 씁니다. 새 키는 새 실행에만 쓰이므로 이전 키도 함께 남겨 두세요.

```rust title="examples/payroll/src/tests.rs" items="a_new_key_and_one_that_is_forgotten"
/// A new key every year, and no key that is older than the data that is kept.
#[tokio::test]
async fn a_new_key_and_one_that_is_forgotten() {
    let workflow = change_salary();
    let kept = MemoryStore::new();
    let kim = |keys: Keyring| {
        let store = kept.clone().codec(keys);
        Client::new(store).by(hr("kim", "red"))
    };
    let first = kim(old());
    first.start(&workflow, "lee-1", &raise()).await.unwrap();

    let new = || Keyring::new("2027", [2; 32]);
    let both = kim(new().with("2026", [1; 32]));
    both.start(&workflow, "lee-2", &raise()).await.unwrap();
    for id in ["lee-1", "lee-2"] {
        assert_eq!(both.explain(id).await.unwrap().unread, None);
    }

    let last = kim(new());
    let unread = last.explain("lee-1").await.unwrap().unread;
    assert_eq!(unread.unwrap(), r#"there is no key "2026" any more"#);
    assert_eq!(last.explain("lee-2").await.unwrap().unread, None);
}
```

1. 모든 프로세스에 `.with(…)`로 새 키를 추가합니다. 새 실행에는 아직 이전 키가 쓰입니다.
2. 그다음 모든 프로세스에서 두 키의 자리를 바꿉니다. 새 키는 `Keyring::new(…)`에, 이전 키는 `.with(…)`에 넣습니다.
3. 아직 읽어야 하는 실행 가운데 이전 키로 시작한 것이 남아 있지 않으면 이전 키를 제거합니다.

암호화를 처음 켤 때도 같습니다. 키 없이 시작한 실행은 그대로 진행되고, 계속 읽을 수 있습니다.

## 키 삭제하기

키가 없으면 누구도 값을 읽을 수 없습니다. 백업에서도 마찬가지입니다. 고객마다 키를 따로 두면, 한 고객의 키를 삭제해
그 고객의 데이터를 모든 곳에서 지울 수 있습니다. 새 실행이 어느 키를 받을지는 `chosen_by`로 정합니다. 무엇을 언제 했는지는 저널에
그대로 남습니다.

그때까지 끝나지 않은 실행은 운영자를 기다립니다. 남은 방법은 두 번째 사람의 승인을 받아 닫는 것(`Action::Close`)뿐입니다. 키가
없는 동안에는 취소해도 아무 일도 일어나지 않습니다. 단계를 되돌리려면 값이 필요하기 때문입니다.

## 암호화 강제하기

설정이 잘못된 프로세스는 누구나 읽을 수 있는 실행을 시작할 수 있습니다. 모든 프로세스에 키를 배포했다면 그런 일을 막아 두세요.

```rust title="examples/payroll/src/tests.rs" items="nobody_starts_without_a_key_any_more"
/// Run this once, when every process has the keys.
#[tokio::test]
async fn nobody_starts_without_a_key_any_more() {
    let kept = MemoryStore::new();
    let operator = Client::new(kept.clone().codec(old())).by(Caller::new("lee"));
    operator.require_encryption().await.unwrap();
    let forgot = Client::new(kept).by(hr("kim", "red"));
    let started = forgot.start(&change_salary(), "lee-1", &raise()).await;
    assert_eq!(started, Err(StartError::CodecRequired));
    // This cannot be undone.
    assert_eq!(
        operator.set_mode(Mode::Open, "why").await,
        Ok::<(), ActError>(())
    );
    assert!(operator.mode().await.unwrap().requires_encryption);
}
```

이 설정은 데이터베이스에 영구히 남습니다.

## 키 관리 서비스의 키

`Keyring`은 키를 프로세스 안에 둡니다. 키가 키 관리 서비스(KMS)에 있다면 `Codec`을 구현하세요. `choose`는 새 실행에 쓸 키
이름을 반환하고, `load`는 이름에 해당하는 키를 반환합니다. 이름은 저널에 저장되므로, 그 서비스가 암호화해서 내준 데이터 키를
그대로 이름으로 써도 됩니다.

서비스가 응답하지 않아도 운영자가 결정할 일은 없습니다. 그런 실행은 5초 뒤에 다시 시도합니다. `load`가 `KeyError::Erased`를
반환할 때만 운영자를 기다립니다.
