---
translates: 20bab08091bf87280df57b8e1e0cbc5c112cb890
title: 다른 데이터베이스 사용하기
description: 작은 trait 두 개를 구현해 SQLite나 트랜잭션이 있는 다른 데이터베이스에 저널을 저장합니다
---

PostgreSQL을 쓴다면 `PgStore`를 고르세요. 단계가 저널과 트랜잭션을 함께 쓸 수 있고(`step_tx`), 애플리케이션의 트랜잭션
안에서 실행을 시작할 수 있습니다(`start_in`). 다른 데이터베이스에는 `ShelfStore`가 있습니다. 문자열 키 아래에 문자열 값을
저장하고 트랜잭션을 지원하는 곳이라면 어디든 저널을 둘 수 있으며, 저장하는 방법은 여러분이 구현합니다.

예제는 데이터베이스 서버 없이 동작하는 프로그램입니다. 차는 3분 동안 우려야 하고, 그사이에 프로그램이 멈추더라도 이
시간은 지켜져야 합니다.

```sh
cargo run -p example-tea -- sencha
^C
cargo run -p example-tea -- sencha
```

저널이 SQLite 파일에 있으므로, 두 번째로 실행하면 첫 번째 실행이 멈춘 곳부터 이어 갑니다.

## Shelf 구현하기

`Shelf`는 트랜잭션을 시작합니다. 트랜잭션은 키로 값을 읽고(`get`), 키의 범위를 순서대로 반환하고(`range`), 키를
쓰거나 삭제하고(`put`), 커밋합니다(`commit`).

```rust title="examples/tea/src/sqlite.rs" items="Shelf:File ShelfTransaction:Texts"
impl Shelf for File {
    type Transaction = Texts;

    async fn begin(&self, for_writing: bool) -> Result<Texts, ShelfError> {
        // SQLite allows one writer at a time. If a transaction says at the start that it will
        // write, nothing can change what it has read.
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

테이블 하나면 충분하고, 애플리케이션 테이블을 그 옆에 두어도 됩니다. 그러면 `ShelfStore::on(shelf)`는 다른 저장소와
똑같이 쓸 수 있습니다. `Client`, `Runner`, Inspector에 넘길 수 있고, 값을 암호화할 수 있으며, 테넌트를 필수로 정할 수도
있습니다.

## 데이터베이스가 보장해야 하는 것

**쓰기 트랜잭션이 읽은 것은 커밋하기 전에 바뀌면 안 됩니다.** 다른 트랜잭션이 그 키를 바꾸거나, 훑어본 범위에 키를
추가하면 둘 가운데 하나만 커밋되어야 합니다. 많은 데이터베이스는 따로 설정하지 않으면 이보다 약하게 보장하고, 그러면 한
실행이 두 번 진행될 수 있습니다. SQLite에서는 쓰기 트랜잭션이 시작할 때 쓰기를 선언하면(`BEGIN IMMEDIATE`) 그
트랜잭션만 쓸 수 있습니다.

여러 트랜잭션이 동시에 쓸 수 있는 데이터베이스라면, 읽은 것을 트랜잭션이 끝날 때까지 잠가야 합니다. MySQL의
`SERIALIZABLE`이 그렇게 합니다. PostgreSQL과 CockroachDB에서는 `SERIALIZABLE`만으로는 부족합니다. 다른 트랜잭션이 읽은 것을
바꾼 뒤에도, 자기가 먼저 실행된 것처럼 커밋될 수 있기 때문입니다. 그러면 저장소를 닫은 뒤에 실행이 시작될 수 있습니다.
이런 데이터베이스에서는 한 번에 하나의 트랜잭션만 쓰게 하세요. PostgreSQL에서는 모든 쓰기 트랜잭션의 첫 문장으로
`LOCK TABLE journal IN EXCLUSIVE MODE`를 실행합니다.

**키는 바이트 순서로 정렬됩니다.** `Z`가 `a`보다 앞입니다. 데이터베이스가 사람이 읽기 좋은 순서로 정렬한다면, 이 열에
MySQL의 `utf8mb4_bin` 같은 바이너리 collation을 지정하세요.

**다른 트랜잭션과 충돌한 트랜잭션은 그 사실을 알려야 합니다.** `ShelfError::conflict()`를 반환하면 Ranvier가 다시
실행합니다. 그 밖의 오류인 `ShelfError::other(error)`는 데이터베이스를 쓸 수 없다는 뜻입니다. 오류는 로그에 남고,
호출자는 `StoreError::Unavailable`을 받습니다. 10초 동안 응답이 없어도 같으며, 이 시간은 `ShelfStore::timeout`으로
바꿉니다.

**트랜잭션은 클 수 있습니다.** 읽기와 쓰기를 번갈아 하고, 값 하나에 실행이 이어 가는 데 필요한 값이 모두 들어 있으며,
실행은 하위 실행과 함께 삭제됩니다. 작은 트랜잭션만 허용하거나, 트랜잭션이 무엇을 다룰지 시작할 때 알아야 하는
데이터베이스에는 맞지 않습니다.

데이터베이스가 이것을 모두 지키는지 짐작하지 마세요. `testing` feature의 `check_shelf`로 확인합니다.

```rust title="examples/tea/src/tests.rs" items="it_can_keep_journals"
#[tokio::test(flavor = "multi_thread")]
async fn it_can_keep_journals() {
    let place = Place::new();
    check_shelf(&File::open(&place.0).await.unwrap()).await;
}
```

흔한 실수들을 검사해서 어떤 것이 틀렸는지 알려 줍니다. 프로덕션과 같은 데이터베이스에, 같은 설정으로 실행하세요. 그
위에서 워크플로를 모든 지점에서 비정상 종료시켜 보는 방법은 [워크플로 테스트하기](/ko/guides/testing/)에 있습니다.

## PgStore와 다른 점

- `step_tx`를 쓰는 단계에는 `PgStore`가 필요합니다.
- 여러 프로세스가 shelf 하나를 함께 쓸 수 있습니다. 다른 프로세스가 쓴 것은 바로 알지 못하고 5초 안에 알게 됩니다.
- 시각은 프로세스마다 자기 시계로 정하므로, 시계들의 차이가 1초 안이어야 합니다. 다른 러너가 살아 있는지는 시계와
  상관없이 판단합니다.
- 중단된 러너의 실행은, 다른 프로세스가 그 러너의 마지막 생존 신호를 처음 본 때부터 30초 뒤에 넘겨받습니다. 막 시작한
  프로세스도 그만큼 기다립니다.
- 상태나 워크플로로 실행을 찾을 때는 모든 실행, 또는 끝나지 않은 모든 실행을 읽습니다. 실행이 수백만 개라면 시간이
  걸립니다.
