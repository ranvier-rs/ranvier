---
translates: 54b050fb5b77e6db6899c5325c30ba4d21571658
title: 두 번 오는 요청
description: 답을 받지 못한 클라이언트가 다시 물어도 일은 한 번만 합니다
sidebar:
  order: 12
---

답을 받지 못한 클라이언트는 일이 되었는지 알 수 없습니다. 다시 요청하면 주문이 둘이 될 수 있고, 하지 않으면 하나도 없을 수 있습니다.
그러니 같은 것을 다시 요청할 방법이 필요합니다.

그 일이 [워크플로](/ko/start/)라면 방법이 이미 있습니다. 같은 id와 같은 입력으로 시작한 것은 한 번만 합니다. 두 번 일어나면 안 되거나
단계가 둘 이상인 일에는 언제나 이것을 쓰세요.

표의 한 행인 댓글처럼 나머지 모든 것에는 policy가 있습니다.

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

클라이언트는 바라는 일마다 UUID 같은 key를 만들고, 다시 요청할 때 같은 key를 보냅니다.

| 요청의 key가 | 답 |
|---|---|
| 처음 보는 것이다 | 일을 한다 |
| 이미 답이 있다 | 같은 답에 header `idempotency-replayed`를 붙인다. cookie는 다시 주지 않는다 |
| 아직 하는 중이다 | 409. 조금 뒤에 다시 묻는다 |
| 다른 일에 쓰였다 | 422 |

key가 있는 요청은 클라이언트가 떠나도 끝까지 하고, 서버를 내릴 때도 기다립니다. key는 `by`가 말하는 사람의 것입니다. 두 사람이 같은 key를
써도 됩니다. `required()`는 key가 없는 요청을 거절합니다.

400 이상인 답은 두지 않습니다. 그때는 아무 일도 하지 않았어야 하기 때문입니다. 그러니 무엇을 한 handler는 오류로 답하면 안 됩니다.

## 할 수 없는 것

handler가 여러분의 데이터베이스에 쓰고, 그다음에 답을 다른 곳에 씁니다. 그 사이에 프로세스가 죽으면 답이 없고, 1분 조금 넘어서 온 요청은
일을 다시 합니다. 처음 요청이 `longest`가 허락한 것보다 오래 걸린 뒤에 온 것도, 처음 것이 그때까지 무엇을 했든 다시 합니다. 여러분의
표에 unique 열을 두면 이 틈이 없어지고, 워크플로를 써도 없어집니다.

## 답을 두는 곳

`IdempotencyMemory`는 프로세스가 하나일 때 씁니다. 여럿이면 모두가 보는 곳이 필요합니다. 거기에 맞게 `IdempotencyStore`를 구현하세요.
예제는 PostgreSQL의 표로 합니다.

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
        // One statement: of two that come at the same time, one waits for the other, and
        // then sees that the place is taken.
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
        // If it is free again by now, the client asks once more.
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

/// Throws away what is over, as it is done once an hour.
pub(crate) async fn clean_up(pool: &PgPool) -> sqlx::Result<u64> {
    let over = sqlx::query("DELETE FROM answers WHERE until <= now()");
    Ok(over.execute(pool).await?.rows_affected())
}
```

답에 든 것은 하루 동안, 또는 `keep`이 말하는 동안 그 표에 있습니다.
