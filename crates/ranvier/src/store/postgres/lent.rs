//! The transaction a step works in.

use super::Error;
use sqlx::{AssertSqlSafe, PgConnection, PgPool, Postgres, Transaction};
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

type Home = Arc<Mutex<Option<Transaction<'static, Postgres>>>>;

/// The transaction of a step. The runner opened it, and commits it together
/// with the result if the step answers `Ok`. It has no method to commit; the
/// step lets go of it.
///
/// It can be used like a [`PgConnection`]: `query.execute(&mut *tx)`. What it
/// must not do:
///
/// - send `COMMIT` or `ROLLBACK` as a text,
/// - change the isolation level, which is READ COMMITTED: lock rows where that
///   is too weak,
/// - change settings with `SET`: `SET LOCAL` ends with the transaction.
pub struct Tx {
    inner: Option<Transaction<'static, Postgres>>,
    home: Home,
}

const HELD: &str = "a step has it until it is dropped";

impl Deref for Tx {
    type Target = PgConnection;

    fn deref(&self) -> &PgConnection {
        self.inner.as_ref().expect(HELD)
    }
}

impl DerefMut for Tx {
    fn deref_mut(&mut self) -> &mut PgConnection {
        self.inner.as_mut().expect(HELD)
    }
}

impl fmt::Debug for Tx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tx")
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        *self.home.lock().unwrap_or_else(PoisonError::into_inner) = self.inner.take();
    }
}

/// A transaction that a write to the journal can be a part of.
pub struct Hold {
    pub(super) tx: Transaction<'static, Postgres>,
    /// When it began, if a step had it: another time is another transaction.
    pub(super) began: Option<i64>,
}

/// Waits for the transaction to come back from a step.
pub struct Lent {
    home: Home,
    began: i64,
    /// The process of the server that has the connection.
    process: i32,
    pool: PgPool,
    is_back: bool,
}

pub(super) async fn lend(pool: &PgPool, limit: Duration) -> Result<(Tx, Lent), Error> {
    let mut tx = pool.begin_with(AssertSqlSafe(begin(limit))).await?;
    // `now()` is the time the transaction began.
    let (process, began) = sqlx::query_as(
        "SELECT pg_catalog.pg_backend_pid(), (extract(epoch FROM pg_catalog.now()) * 1000000)::int8",
    )
    .fetch_one(&mut *tx)
    .await?;
    let home = Home::default();
    let lent = Lent {
        home: home.clone(),
        began,
        process,
        pool: pool.clone(),
        is_back: false,
    };
    let tx = Tx {
        inner: Some(tx),
        home,
    };
    Ok((tx, lent))
}

/// Begins a transaction whose locks do not stay if this process or the network
/// is gone.
pub(super) fn begin(limit: Duration) -> String {
    let limit = limit.as_millis().clamp(1, i32::MAX as u128);
    format!(
        "BEGIN ISOLATION LEVEL READ COMMITTED READ WRITE; \
         SET LOCAL idle_in_transaction_session_timeout = {limit}; \
         SET LOCAL statement_timeout = {limit}"
    )
}

impl Lent {
    pub(super) fn back(mut self) -> Option<Hold> {
        let tx = self.home.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = { tx }.take()?;
        self.is_back = true;
        Some(Hold {
            tx,
            began: Some(self.began),
        })
    }
}

impl Drop for Lent {
    /// The step panicked, ran out of time or kept its transaction. A statement
    /// of it may still run, and what it left on the connection is not known, so
    /// the server ends the connection; the pool opens another one.
    fn drop(&mut self) {
        if self.is_back {
            return;
        }
        let (home, pool) = (self.home.clone(), self.pool.clone());
        let (process, began) = (self.process, self.began);
        let end = async move {
            // The time makes sure that it is still the same connection.
            let ended = sqlx::query(
                "SELECT pg_catalog.pg_terminate_backend(pid) FROM pg_catalog.pg_stat_activity \
                 WHERE pid = $1 AND (extract(epoch FROM xact_start) * 1000000)::int8 = $2",
            )
            .bind(process)
            .bind(began)
            .execute(&pool)
            .await;
            if let Err(error) = ended {
                tracing::warn!(%error, "the connection of a step could not be ended");
            }
            drop(home.lock().unwrap_or_else(PoisonError::into_inner).take());
        };
        // Without a runtime the process ends, and its connections with it.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(end);
        }
    }
}
