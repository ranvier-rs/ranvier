//! Answers in PostgreSQL, for all processes of the application.

use ranvier_http::{CheckError, Claim, Claimed, IdempotencyStore};
use sqlx::PgPool;
use std::time::Duration;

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
