---
translates: fcdaa11b88a11ccdff2f53c77b45dd8d1723110d
title: 같은 것을 고칠 때
description: 남이 더 빨랐다는 까닭으로 쓴 것을 잃지 않고, 이미 가진 것을 두 번 받지 않는다
---

Ann과 Bob이 같은 페이지를 엽니다. Ann이 한 줄을 고치고 저장합니다. 그다음 Bob도 저장하면 Ann이 쓴 것이 사라집니다. 아무도 잘못하지
않았는데도 그렇습니다. HTTP에는 이것을 막는 header가 있습니다. 응답은 어느 상태를 보여 주는지 말하고, 고치는 요청은 어느 상태를
보았는지 말합니다.

```sh
cargo run -p example-wiki
curl -i localhost:3000/pages -H 'content-type: application/json' -d '{"text": "Tea"}'
curl -i -X PUT localhost:3000/pages/1 -H 'if-match: "1"' -H 'content-type: application/json' -d '{"text": "Tea and milk"}'
```

마지막 것을 한 번 더 보내면 412입니다. 버전 1은 이제 없습니다.

## 어느 상태인가

```rust title="examples/wiki/src/main.rs" items="show"
async fn show(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
) -> Result<(ETag, Json<Page>), Problem> {
    let pages = wiki.pages();
    let (version, page) = pages.get(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    Ok((ETag::of(version), Json(page.clone())))
}
```

응답 앞의 `ETag`가 어느 상태인지 말합니다. 고칠 때마다 오르는 버전을 쓰세요. 표의 열 하나면 됩니다. 마지막으로 고친 시각도, 같은
시각에 둘이 있을 수 없다면 됩니다. 둘 다 없는 것은 `ETag::of_value(&value)`가 hash를 만듭니다. 그 값에 `HashSet`이 있으면 안
됩니다. 순서가 매번 다릅니다.

응답이 달라지면 이것도 달라져야 합니다. 페이지가 주인의 이름도 보여 준다면, 이름이 바뀔 때 버전도 오르거나 이름의 버전이 함께
들어가야 합니다: `ETag::of(format!("{}-{}", page.version, owner.version))`.

## 클라이언트가 이미 가진 것

다시 묻는 클라이언트는 가진 것을 `if-none-match`에 적습니다. 그대로이면 응답은 본문 없는 304입니다. 여러분이 할 일은 없고,
브라우저도 `fetch`까지 포함해 스스로 합니다. 스크립트는 전에 받은 응답을 다시 받습니다.

handler는 그래도 실행됩니다. 아끼는 것은 회선이지 데이터베이스가 아닙니다.

304는 누군가 응답을 가지고 있어야 뜻이 있습니다. `cache-control`에 다른 말을 적지 않으면 물어본 쪽만 가지고 있을 수 있고, 쓸 때마다
다시 물어야 합니다.

## 클라이언트가 본 것

```rust title="examples/wiki/src/main.rs" items="change"
async fn change(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
    seen: IfMatch,
    Json(new): Json<Page>,
) -> Result<(ETag, NoContent), Problem> {
    // Nobody else can change it between the look and the change.
    let mut pages = wiki.pages();
    let (version, page) = pages.get_mut(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    seen.is(&ETag::of(*version))?;
    *version += 1;
    *page = new;
    Ok((ETag::of(*version), NoContent))
}
```

`IfMatch`를 받는 handler는 클라이언트가 무엇을 보았는지 말할 때만 불립니다. 말하지 않으면 응답은 428입니다. `is`가 지금의 것과
비교하고, 남이 더 빨랐으면 412입니다.

**비교와 고치기를 한 번에 하세요.** 예제는 둘을 하는 동안 lock을 쥐고 있습니다. 데이터베이스에서는 버전이 고치기의 조건입니다.

```sql
UPDATE pages SET text = $1, version = version + 1 WHERE id = $2 AND version = $3
```

`seen.version::<i32>()?`가 `$3`입니다. 바뀐 행이 없으면 `IfMatch::changed()`로 답하고, 그런 페이지가 아예 없으면 404로 답합니다. 먼저
보고 그다음에 고치는 것으로는 모자랍니다. 그 사이에 남이 들어올 틈이 있습니다.

## 412를 받으면

클라이언트는 페이지를 다시 받아 사람에게 둘을 보여 주거나, 할 수 있다면 스스로 합칩니다. 새 tag로 그냥 다시 보내면 안 됩니다. 이
header가 막으려는 것이 바로 그것입니다.

저장하는 중에 연결이 끊긴 클라이언트는 저장되었는지 모릅니다. 다시 물으면 자기가 고친 것 때문에 412를 받을 수 있습니다. route의
둘레에 [`Idempotency`](/ko/guides/twice/)가 있으면 그 대신 첫 응답을 받습니다.

## 워크플로에는 쓰지 않습니다

실행에는 자기 순서가 있고 아무도 뒤에서 바꾸지 못합니다. 이것은 애플리케이션이 스스로 보관하는 것을 위한 것입니다.
