---
translates: 3c0c3f3198a2ff7ca8a8a9aa01c51f26cf9c7393
title: 고른 데이터베이스에
description: 작은 trait 둘로 SQLite나 거래가 있는 다른 것에 저널을 둔다
---

PostgreSQL이 있으면 `PgStore`를 쓰세요. 단계가 거래를 함께 쓸 수 있고, 여러분의 거래 안에서 실행을 시작할 수 있습니다. 그 밖의 것에는
`ShelfStore`가 있습니다. 이름을 붙여 글을 둘 수 있는 곳이면 어디든 저널을 둡니다. 어떻게 두는지는 여러분이 말해 줍니다.

예제는 데이터베이스 서버가 없는 프로그램입니다. 차는 3분 동안 우려야 하고, 그사이에 누가 프로그램을 멈춰도 그래야 합니다.

```sh
cargo run -p example-tea -- sencha
^C
cargo run -p example-tea -- sencha
```

저널은 SQLite 파일에 있고, 두 번째에는 하던 데서 이어 갑니다.

## 선반

`Shelf`는 거래를 시작합니다. 거래는 이름으로 글을 꺼내고, 몇 개를 차례대로 주고, 하나를 두고, 확정합니다.

```rust title="examples/tea/src/sqlite.rs" items="Shelf:File ShelfTransaction:Texts"
impl Shelf for File {
    type Transaction = Texts;

    async fn begin(&self, for_writing: bool) -> Result<Texts, ShelfError> {
        // There is only one at a time that writes. If it says so at the beginning, nothing can
        // change what it has read.
        let begun = match for_writing {
            true => self.0.begin_with("BEGIN IMMEDIATE").await,
            false => self.0.begin().await,
        };
        begun.map(Texts).map_err(failed)
    }
}

impl ShelfTransaction for Texts {
    async fn get(&mut self, name: &str) -> Result<Option<String>, ShelfError> {
        let query = sqlx::query_scalar("SELECT text FROM journal WHERE name = $1");
        let found = query.bind(name).fetch_optional(&mut *self.0).await;
        found.map_err(failed)
    }

    async fn range(
        &mut self,
        after: &str,
        before: &str,
        most: usize,
    ) -> Result<Vec<(String, String)>, ShelfError> {
        let query = sqlx::query_as(
            "SELECT name, text FROM journal WHERE name > $1 AND name < $2 ORDER BY name LIMIT $3",
        );
        let query = query.bind(after).bind(before).bind(most as i64);
        query.fetch_all(&mut *self.0).await.map_err(failed)
    }

    async fn put(&mut self, name: &str, text: Option<&str>) -> Result<(), ShelfError> {
        let query = match text {
            Some(text) => sqlx::query("INSERT OR REPLACE INTO journal VALUES ($1, $2)")
                .bind(name)
                .bind(text),
            None => sqlx::query("DELETE FROM journal WHERE name = $1").bind(name),
        };
        query.execute(&mut *self.0).await.map_err(failed)?;
        Ok(())
    }

    async fn commit(self) -> Result<(), ShelfError> {
        self.0.commit().await.map_err(failed)
    }
}
```

표 하나면 되고, 여러분의 표가 그 옆에 있어도 됩니다. `ShelfStore::on(shelf)`는 다른 저장소와 똑같이 쓰입니다. `Client`, `Runner`,
Inspector가 받고, 값을 암호화할 수 있고, tenant를 반드시 말하게 할 수도 있습니다.

## 지켜야 하는 것

**쓰는 거래가 읽은 것은 그 사이에 바뀌지 않아야 합니다.** 다른 거래가 그것을 바꾸거나, 찾아보고 없던 자리에 무엇을 더하면, 둘 가운데
하나만 commit할 수 있어야 합니다. 많은 데이터베이스가 따로 말하지 않으면 이보다 덜 지키고, 그러면 한 실행이 두 번 이어질 수
있습니다. SQLite에서는 쓸 거래가 처음에 그렇다고 말하면 다른 거래가 끼어들지 않습니다.

여럿이 함께 쓸 수 있는 데이터베이스라면 읽은 것을 끝까지 잠가야 합니다. MySQL의 `SERIALIZABLE`이 그렇게 합니다. PostgreSQL과
CockroachDB의 `SERIALIZABLE`은 모자랍니다. 다른 거래가 읽은 것을 바꾼 뒤에도, 그보다 먼저 온 것처럼 commit될 수 있습니다. 그러면 저장소를
닫은 뒤에 실행이 시작될 수 있습니다. 그런 데이터베이스에서는 한 번에 하나만 쓰게 하세요. PostgreSQL이라면 쓰는 거래의 첫 문장이
`LOCK TABLE journal IN EXCLUSIVE MODE`입니다.

**이름은 바이트의 차례입니다.** `Z`가 `a`보다 앞입니다. 사람이 읽기 좋게 정렬하는 데이터베이스라면 이 열의 collation을 바꿔야 합니다.
MySQL의 `utf8mb4_bin` 같은 것입니다.

**다른 거래와 부딪힌 거래는 그렇다고 말합니다.** `ShelfError::conflict()`를 돌려주면 다시 합니다. 그 밖의 오류는
`ShelfError::other(error)`이고, 데이터베이스가 답하지 않는다는 뜻입니다. 오류는 여러분의 log에 남고, 물어본 쪽은
`StoreError::Unavailable`을 받습니다. 10초 동안 답이 없어도 같습니다. 이 시간은 `ShelfStore::timeout`으로 바꿉니다.

**거래는 클 수 있습니다.** 읽기와 쓰기를 번갈아 하고, 글 하나에 실행이 이어 갈 값이 모두 들어 있으며, 실행은 자식들과 함께 지워집니다.
작은 거래만 받거나 무엇이 들어갈지 처음에 다 알아야 하는 데이터베이스는 맞지 않습니다.

이것을 다 지키는지 짐작하지 마세요. feature `testing`의 `check_shelf`가 알아봅니다.

```rust title="examples/tea/src/tests.rs" items="it_can_keep_journals"
#[tokio::test(flavor = "multi_thread")]
async fn it_can_keep_journals() {
    let place = Place::new();
    check_shelf(&File::open(&place.0).await.unwrap()).await;
}
```

흔한 실수들을 알고 있어서 무엇이 틀렸는지 말해 줍니다. 운영에서 쓸 것과 같은 데이터베이스에, 같은 설정으로 돌리세요. 그 위에서
워크플로를 모든 자리에서 죽여 보는 방법은 [시험하기](/ko/guides/testing/)에 있습니다.

## 다른 점

- `step_tx`를 쓰는 단계에는 `PgStore`가 필요합니다.
- 여러 프로세스가 선반 하나를 함께 쓸 수 있습니다. 다른 프로세스가 쓴 것은 바로가 아니라 5초 안에 압니다.
- 시각은 프로세스마다 자기 시계로 봅니다. 시계들이 1초 안에서 맞아야 합니다. 다른 runner가 살아 있는지는 시계가 어긋나도 바르게 압니다.
- 죽은 runner가 하던 일은 다른 runner가 그 runner를 처음 본 때부터 30초 뒤에 이어받습니다. 막 시작한 프로그램도 그만큼 기다립니다.
- 상태나 워크플로로 실행을 찾을 때는 하나씩 봅니다. 끝나지 않은 것만 찾으면 끝나지 않은 것만 봅니다. 실행이 수백만이면 시간이
  걸립니다.
