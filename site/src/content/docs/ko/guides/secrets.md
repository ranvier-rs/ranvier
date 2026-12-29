---
translates: a43d67352b43422a66f7cfd331e48477033b4233
title: 아무도 읽으면 안 되는 값
description: 저널의 값을 암호화하고, 열쇠를 바꾸고, 열쇠를 잊습니다
sidebar:
  order: 8
---

저널에는 모든 실행의 입력과 모든 단계의 결과가 있습니다. 다른 프로세스가 이어서 할 수 있어야 하기 때문입니다. 사람이나 돈에 관한
값이라면 암호화하세요. 그러면 데이터베이스와 그 백업에는 열쇠 없이 읽을 수 있는 값이 없고, 열쇠는 여러분의 프로세스에만 있습니다.

[급여 예제](/ko/guides/people/)처럼 저장소에 `Keyring`을 줍니다. `ranvier`의 feature `encrypt`가 필요합니다.

```rust title="examples/payroll/src/main.rs" items="store"
/// Only what has the key can read an amount. And who forgets to say for which
/// company they ask gets an error, not all of them.
fn store(keys: Keyring) -> MemoryStore {
    MemoryStore::new().codec(keys).tenant_required()
}
```

열쇠는 무작위 32바이트입니다. 다른 비밀을 두는 곳에 두고, 다른 곳에도 하나 더 두세요. 열쇠가 없으면 값을 잃습니다. 저장소를 쓰는
모든 프로세스에 열쇠가 있어야 합니다.

## 암호화되는 것

| 암호화된다 | 읽을 수 있다 |
|---|---|
| 입력과 결과 | 실행의 id, 워크플로와 단계의 이름 |
| 신호의 답 | 상태와 시각과 까닭 |
| 위치와 `mark` | 누가 했는지: tenant, 역할, claim |
| 사람이 일어났다고 한 것 | 열쇠의 이름 |

그러니 id나 실패의 까닭에 비밀을 넣지 마세요. 단계가 다른 곳에 하는 일은, 같은 데이터베이스에 하더라도, 그 단계의 몫입니다.

값은 자기 자리에서만 열립니다. 데이터베이스에 쓸 수 있는 사람도 한 실행에 다른 실행의 결과를 끼워 넣지 못합니다.

## 새 열쇠

실행은 끝까지 자기 열쇠를 씁니다. 새 열쇠는 새 실행을 위한 것이므로 옛 열쇠도 함께 주세요.

```rust title="examples/payroll/src/tests.rs" items="a_new_key_and_one_that_is_forgotten"
/// A new key every year, and none that is older than what is kept.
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

1. 모든 프로세스에 `.with(…)`로 새 열쇠를 더합니다. 새 실행에는 아직 옛 열쇠를 씁니다.
2. 그다음에 모든 프로세스에서 순서를 바꿉니다.
3. 아직 읽고 싶은 실행 가운데 옛 열쇠로 시작한 것이 없어지면 옛 열쇠를 뺍니다.

암호화를 처음 켤 때도 같습니다. 열쇠 없이 시작한 것은 그대로 이어 가고, 계속 읽을 수 있습니다.

## 열쇠 잊기

열쇠가 없으면 아무도 값을 읽지 못합니다. 백업에서도 그렇습니다. 고객마다 열쇠를 따로 두면 한 고객의 데이터를 모든 곳에서 이렇게
지울 수 있습니다. 실행이 어느 열쇠를 받는지는 `chosen_by`가 말합니다. 무엇을 언제 했는지는 저널에 그대로 남습니다.

그때까지 끝나지 않은 실행은 사람을 기다립니다. 남은 길은 두 사람이 동의해서 닫는 것(`Action::Close`)뿐입니다. 열쇠가 없는 동안은
취소해도 아무 일도 하지 않습니다. 단계를 되돌리려면 값이 필요하기 때문입니다.

## 열쇠 없이는 아무것도

설정이 잘못된 프로세스는 누구나 읽을 수 있는 실행을 시작할 수 있습니다. 모든 프로세스에 열쇠가 있게 되면 막아 두세요.

```rust title="examples/payroll/src/tests.rs" items="nobody_starts_without_a_key_any_more"
/// Done once, when every process has the keys.
#[tokio::test]
async fn nobody_starts_without_a_key_any_more() {
    let kept = MemoryStore::new();
    let operator = Client::new(kept.clone().codec(old())).by(Caller::new("lee"));
    operator.require_encryption().await.unwrap();
    let forgot = Client::new(kept).by(hr("kim", "red"));
    let started = forgot.start(&change_salary(), "lee-1", &raise()).await;
    assert_eq!(started, Err(StartError::CodecRequired));
    // There is no way back.
    assert_eq!(
        operator.set_mode(Mode::Open, "why").await,
        Ok::<(), ActError>(())
    );
    assert!(operator.mode().await.unwrap().requires_encryption);
}
```

데이터베이스가 이것을 영영 지킵니다.

## 서비스에 있는 열쇠

`Keyring`은 열쇠를 프로세스 안에 둡니다. 열쇠를 내주는 서비스가 있으면 `Codec`을 구현하세요. `choose`는 새 실행에 쓸 열쇠의 이름을,
`load`는 이름으로 열쇠를 줍니다. 이름은 저널에 있으므로, 그 서비스가 암호화한 모습의 데이터 열쇠여도 됩니다.

서비스가 답하지 않는 것은 사람에게 물을 일이 아닙니다. 그런 실행은 5초 뒤에 다시 합니다. `load`가 `KeyError::Erased`라고 할 때만
사람을 기다립니다.
