---
title: Requests that come twice
description: A client that got no answer asks again, and the thing is done once
sidebar:
  order: 11
---

A client that does not get an answer cannot know whether the thing was done. If it asks again, there may be two orders, and
if it does not, there may be none. So it needs a way to ask for the same thing again.

If the thing is a [workflow](/start/), there is one already: a start with the same id and the same input is done once. Take
that whenever something must not happen twice, or has more than one step.

For everything else, such as a comment that is one row in a table, there is a policy:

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

The client makes up a key for each thing it wants, such as a UUID, and sends the same one if it asks again:

| A request with a key that | Answer |
|---|---|
| is new | It is done. |
| has an answer | The same answer, with the header `idempotency-replayed`. A cookie is not given again. |
| is under way | 409. Ask again a little later. |
| was for something else | 422 |

A request with a key is done to its end, also if the client goes away, and the server waits for it when it stops. A key
belongs to whoever `by` says: two people can have the same one. `required()` refuses requests without a key.

An answer of 400 or more is not kept, since nothing should have been done then. So a handler that has done something must
not answer with an error.

## What it cannot do

The handler writes into your database, and then its answer is written somewhere else. If the process dies between the two, the
answer is missing, and a request that comes a little more than a minute later is done again. So is one that comes after the
first has taken longer than `longest` allows, whatever that one had done by then. A unique column in your own table closes
these gaps, and so does a workflow.

## Where the answers are

`IdempotencyMemory` is for a single process. If there are more, they need a place that all of them see. Implement
`IdempotencyStore` for it; the example does so with a table in PostgreSQL:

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

What is in the answers is in that table for a day, or as long as `keep` says.
