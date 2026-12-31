---
title: Handling duplicate requests
description: A client that got no response retries, and the request is still carried out only once
---

A client that gets no response cannot know whether its request was carried out. If it retries, there may be two orders;
if it does not, there may be none. So it needs a way to send the same request again safely. A request that is safe to
send more than once is called idempotent.

If the request starts a [workflow](/start/), this is built in: starting with the same ID and the same input runs the
workflow only once. Use a workflow whenever something must not happen twice, or has more than one step.

For everything else, such as a comment that is one row in a table, use the `Idempotency` policy:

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

The client generates a key for each operation, such as a UUID, sends it in the `idempotency-key` header, and sends the
same key again when it retries:

| A request whose key | Response |
|---|---|
| is new | The handler runs. |
| already has a response | The same response, with the header `idempotency-replayed`. Cookies are not set again. |
| is still in progress | 409. Retry a little later. |
| was used for a different request | 422 |

A request with a key runs to completion even if the client disconnects, and the server waits for it when it shuts down.
A key belongs to the owner that `by` returns, so two users can use the same key without conflict. `required()` refuses
requests without a key.

A response with a status of 400 or higher is not stored, because the request should not have changed anything in that
case. So a handler that has already changed something must not respond with an error.

## Limitations

The handler writes to your database, and then its response is stored somewhere else. If the process dies between the two,
no response is stored, and a retry that comes a little more than a minute later (the default of `longest`) runs the
handler again. The same happens to a retry after the first request has taken longer than `longest` allows, whatever the
first request had done by then. A unique column in your own table closes these gaps, and so does a workflow.

## Storing responses

`IdempotencyMemory` is for a single process. With more than one process, they all need a shared store. Implement
`IdempotencyStore` for it; the example uses a table in PostgreSQL:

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

Stored responses stay in that table for a day, or for as long as `keep` specifies.
