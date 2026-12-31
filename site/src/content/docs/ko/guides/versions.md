---
translates: 16f8688708d1006cbc3468f32a0422c4174c5d45
title: ETag로 동시 수정 충돌 막기
description: 한 사람의 저장이 다른 사람의 수정을 모르게 덮어쓰지 않게 하고, 클라이언트가 이미 가진 응답은 다시 보내지 않습니다
---

Ann과 Bob이 같은 페이지를 엽니다. Ann이 한 줄을 고쳐 저장합니다. 그다음 Bob도 저장하면, 아무도 잘못하지 않았는데 Ann이 고친
내용이 사라집니다. 이것을 갱신 손실(lost update)이라고 합니다. HTTP에는 이를 막는 헤더가 있습니다. 응답은 자신이 보여 주는
버전을 알리고(`etag`), 수정 요청은 자신이 어느 버전을 바탕으로 했는지 알립니다(`if-match`).

```sh
cargo run -p example-wiki
curl -i localhost:3000/pages -H 'content-type: application/json' -d '{"text": "Tea"}'
curl -i -X PUT localhost:3000/pages/1 -H 'if-match: "1"' -H 'content-type: application/json' -d '{"text": "Tea and milk"}'
```

`PUT`을 한 번 더 보내면 응답은 412입니다. 버전 1은 이제 없기 때문입니다.

## 버전 알려 주기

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

응답 본문 앞에 함께 반환하는 `ETag`가 그 응답이 어느 버전인지 알립니다. 수정할 때마다 1씩 올라가는 버전 번호를 쓰세요. 테이블의 열
하나면 됩니다. 두 수정이 같은 시각에 일어날 수 없다면 마지막으로 수정한 시각도 버전으로 쓸 수 있습니다. 둘 다 없는 데이터는
`ETag::of_value(&value)`로 값의 해시를 만듭니다. 이때 값에 `HashSet`이 들어 있으면 안 됩니다. 순서가 매번 달라지기 때문입니다.

응답이 달라지면 태그도 반드시 달라져야 합니다. 페이지가 소유자의 이름도 보여 준다면, 이름이 바뀔 때 페이지의 버전을 올리거나
소유자의 버전을 태그에 함께 넣어야 합니다: `ETag::of(format!("{}-{}", page.version, owner.version))`.

## 클라이언트가 이미 가진 응답 다시 보내지 않기

페이지를 다시 요청하는 클라이언트는 이미 가진 태그를 `if-none-match`에 담아 보냅니다. 그 태그가 여전히 최신이면 응답은 본문 없는
304입니다. 따로 작성할 코드는 없고, 브라우저는 `fetch`를 쓸 때도 이를 알아서 처리합니다. 스크립트는 전에 받은 응답을 그대로
받습니다.

핸들러는 그래도 실행되므로, 줄어드는 것은 네트워크 전송량이지 데이터베이스 작업이 아닙니다.

304는 누군가 응답을 저장해 두었을 때만 쓸모가 있습니다. `cache-control`을 따로 정하지 않으면 요청한 클라이언트만 응답을 저장할 수
있고, 저장한 응답을 쓸 때마다 서버에 확인해야 합니다.

## 오래된 버전을 바탕으로 한 수정 거절하기

```rust title="examples/wiki/src/main.rs" items="change"
async fn change(
    State(wiki): State<Wiki>,
    Path(id): Path<usize>,
    seen: IfMatch,
    Json(new): Json<Page>,
) -> Result<(ETag, NoContent), Problem> {
    // Nobody else can change the page between the check and the update.
    let mut pages = wiki.pages();
    let (version, page) = pages.get_mut(id.wrapping_sub(1)).ok_or_else(nowhere)?;
    seen.is(&ETag::of(*version))?;
    *version += 1;
    *page = new;
    Ok((ETag::of(*version), NoContent))
}
```

`IfMatch`를 받는 핸들러는 클라이언트가 자신이 본 버전을 알릴 때만 호출됩니다. 알리지 않으면 응답은 428입니다. `is`는 그 버전을
현재 버전과 비교하고, 다른 사람이 먼저 저장했다면 412를 반환합니다.

**비교와 수정은 한 번에 하세요.** 예제는 비교하고 수정하는 동안 락을 계속 잡고 있습니다. 데이터베이스에서는 버전을 수정의
조건으로 넣습니다.

```sql
UPDATE pages SET text = $1, version = version + 1 WHERE id = $2 AND version = $3
```

`seen.version::<i32>()?`가 `$3`입니다. 수정된 행이 없으면 `IfMatch::changed()`로 응답하고, 그런 페이지가 아예 없으면 404로
응답합니다. 먼저 읽고 그다음에 수정하는 것으로는 부족합니다. 그 사이에 다른 사람이 저장할 수 있습니다.

## 412 처리하기

클라이언트는 페이지를 다시 받아 두 버전을 사용자에게 보여 주거나, 할 수 있다면 직접 합칩니다. 새 태그로 수정 내용을 그냥 다시
보내면 안 됩니다. 이 헤더가 막으려는 덮어쓰기가 바로 그것입니다.

저장하는 도중에 연결이 끊긴 클라이언트는 저장이 되었는지 알 수 없습니다. 재시도하면 자신이 앞서 저장한 수정 때문에 412를 받을
수 있습니다. 라우트에 [`Idempotency`](/ko/guides/twice/)를 적용하면 412 대신 첫 응답을 받습니다.

## 워크플로에는 필요 없음

실행의 변경은 하나의 순서대로 일어나고, 워크플로 모르게 실행을 바꾸는 것은 없습니다. ETag는 애플리케이션이 직접 저장하는
데이터에 쓰세요.
