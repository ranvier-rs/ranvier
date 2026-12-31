---
translates: f7b86469101f1536cf410d0db79016382eb61a77
title: 중복 요청 처리하기
description: 응답을 받지 못한 클라이언트가 재시도해도 요청은 한 번만 처리됩니다
---

응답을 받지 못한 클라이언트는 요청이 처리되었는지 알 수 없습니다. 재시도하면 주문이 두 건이 될 수 있고, 재시도하지 않으면 한
건도 없을 수 있습니다. 그래서 같은 요청을 안전하게 다시 보낼 방법이 필요합니다. 여러 번 보내도 결과가 같은 요청을 멱등한
요청이라고 합니다.

요청이 [워크플로](/ko/start/)를 시작한다면 이 방법은 이미 들어 있습니다. 같은 ID와 같은 입력으로 시작하면 워크플로는 한 번만
실행됩니다. 두 번 일어나면 안 되는 일이나 단계가 둘 이상인 일에는 언제나 워크플로를 쓰세요.

테이블의 한 행인 댓글처럼 그 밖의 경우에는 `Idempotency` 정책을 씁니다.

```rust title="examples/once/src/main.rs" items="routes"
fn routes(pool: &PgPool) -> Routes<PgPool> {
    let once = Idempotency::by(|user: &User| user.0.clone(), Answers(pool.clone()));
    let write_one = Routes::new().post("/", write).policy(once.required());
    let comments = Routes::new().get("/", read).nest("/", write_one);
    Routes::new().nest("/comments", comments).recommended()
}
```

```sh
DATABASE_URL=postgres://… cargo run -p example-once
curl localhost:3000/comments -H 'x-user: ann' -H 'idempotency-key: 7f1c' \
    -H 'content-type: application/json' -d '{"text": "Good."}' -i
```

클라이언트는 작업마다 UUID 같은 키를 만들어 `idempotency-key` 헤더로 보내고, 재시도할 때는 같은 키를 다시 보냅니다.

| 요청의 키 | 응답 |
|---|---|
| 처음 받은 키 | 핸들러를 실행합니다. |
| 이미 응답이 있는 키 | 같은 응답에 `idempotency-replayed` 헤더를 붙여 돌려줍니다. 쿠키는 다시 설정하지 않습니다. |
| 아직 처리 중인 키 | 409를 돌려줍니다. 잠시 뒤에 재시도하면 됩니다. |
| 다른 요청에 쓰인 키 | 422를 돌려줍니다. |

키가 있는 요청은 클라이언트의 연결이 끊겨도 끝까지 처리되고, 서버도 종료할 때 그 요청이 끝나기를 기다립니다. 키는 `by`가
반환하는 소유자의 것이므로, 두 사용자가 같은 키를 써도 충돌하지 않습니다. `required()`는 키가 없는 요청을 거절합니다.

상태 코드가 400 이상인 응답은 저장하지 않습니다. 그런 경우에는 요청이 아무것도 바꾸지 않았어야 하기 때문입니다. 그러니 이미
무언가를 바꾼 핸들러는 오류로 응답하면 안 됩니다.

## 한계

핸들러가 데이터베이스에 쓰고, 그다음에 응답이 다른 곳에 저장됩니다. 그 사이에 프로세스가 죽으면 응답은 저장되지 않고, 1분이
조금 지나서(`longest`의 기본값) 온 재시도는 핸들러를 다시 실행합니다. 첫 요청이 `longest`가 허용하는 시간보다 오래 걸린 뒤에
온 재시도도, 첫 요청이 그때까지 무엇을 했든 핸들러를 다시 실행합니다. 여러분의 테이블에 고유(`UNIQUE`) 제약을 둔 열이 있으면 이 틈이 사라지고,
워크플로를 써도 사라집니다.

## 응답 저장하기

`IdempotencyMemory`는 프로세스가 하나일 때 씁니다. 프로세스가 여럿이면 모두가 함께 쓰는 저장소가 필요합니다. 그 저장소에 맞게
`IdempotencyStore`를 구현하세요. 예제는 PostgreSQL의 테이블을 씁니다.

```rust title="examples/once/src/answers.rs" items="TABLE Answers IdempotencyStore:Answers clean_up"
pub(crate) const TABLE: &str = "CREATE TABLE IF NOT EXISTS answers (
    place       text PRIMARY KEY,
    fingerprint text NOT NULL,
    owner       text NOT NULL,
    until       timestamptz NOT NULL,
    answer      bytea
)";

pub(crate) struct Answers(pub(crate) PgPool);

impl IdempotencyStore for Answers {
    async fn begin(&self, claim: &Claim, longest: Duration) -> Result<Claimed, CheckError> {
        // A single statement: if two requests arrive at the same time, one waits for the
        // other and then sees that the key is taken.
        let taken = sqlx::query(
            "INSERT INTO answers (place, fingerprint, owner, until)
             VALUES ($1, $2, $3, now() + $4 * interval '1 second')
             ON CONFLICT (place) DO UPDATE SET
                 fingerprint = excluded.fingerprint, owner = excluded.owner,
                 until = excluded.until, answer = NULL
             WHERE answers.until <= now()",
        );
        let taken = taken.bind(&claim.place).bind(&claim.fingerprint);
        let taken = taken.bind(&claim.owner).bind(longest.as_secs_f64());
        if taken.execute(&self.0).await?.rows_affected() == 1 {
            return Ok(Claimed::New);
        }
        let entry = sqlx::query_as("SELECT fingerprint, answer FROM answers WHERE place = $1");
        let entry = entry.bind(&claim.place).fetch_optional(&self.0).await?;
        // If the key is free again by now, the client has to retry.
        let (fingerprint, answer) = entry.unwrap_or((claim.fingerprint.clone(), None));
        Ok(Claimed::Taken {
            fingerprint,
            answer,
        })
    }

    async fn finish(
        &self,
        claim: &Claim,
        answer: Option<(&[u8], Duration)>,
    ) -> Result<(), CheckError> {
        let change = match answer {
            Some((answer, keep)) => sqlx::query(
                "UPDATE answers SET answer = $3, until = now() + $4 * interval '1 second'
                 WHERE place = $1 AND owner = $2",
            )
            .bind(&claim.place)
            .bind(&claim.owner)
            .bind(answer)
            .bind(keep.as_secs_f64()),
            None => sqlx::query("DELETE FROM answers WHERE place = $1 AND owner = $2")
                .bind(&claim.place)
                .bind(&claim.owner),
        };
        change.execute(&self.0).await?;
        Ok(())
    }
}

/// Deletes expired entries. Call it once an hour.
pub(crate) async fn clean_up(pool: &PgPool) -> sqlx::Result<u64> {
    let over = sqlx::query("DELETE FROM answers WHERE until <= now()");
    Ok(over.execute(pool).await?.rows_affected())
}
```

저장된 응답은 하루 동안, 또는 `keep`으로 정한 기간 동안 그 테이블에 남습니다.
