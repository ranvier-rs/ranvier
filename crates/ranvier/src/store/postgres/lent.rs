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
/// - change settings with `SET`: `SET LOCAL` ends with the transaction. A limit
///   that is set like this holds for the write of the result as well.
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
    /// If a step had it.
    pub(super) loan: Option<Loan>,
}

/// Which transaction a step was lent.
#[derive(Clone)]
pub(super) struct Loan {
    /// The process of the server that has the connection.
    process: i32,
    /// When the transaction began: another time is another transaction.
    pub(super) began: i64,
    /// Its number. A write to the journal gives it one in any case.
    number: String,
}

/// Whether the transaction of a process is still the one that was lent. It is
/// asked with another connection: after an error this one answers nothing, and
/// PostgreSQL does not say any more when its transaction began. A process that
/// is younger has only got the number of the one that is meant.
const IS_LENT: &str = "CASE state \
       WHEN 'idle in transaction (aborted)' \
         THEN pg_catalog.pg_xact_status($3::text::xid8) = 'aborted' \
       WHEN 'disabled' THEN pg_catalog.pg_xact_status($3::text::xid8) <> 'committed' \
       ELSE coalesce((extract(epoch FROM xact_start) * 1000000)::int8 = $2, false) END \
     FROM pg_catalog.pg_stat_activity \
     WHERE pid = $1 AND datname = pg_catalog.current_database() \
       AND backend_start <= pg_catalog.to_timestamp($2::float8 / 1000000)";

impl Loan {
    /// False if the step ended the transaction itself. If the connection is
    /// gone, nobody can tell, and it was most likely not the step.
    pub(super) async fn is_open(&self, own: &PgPool) -> Result<bool, Error> {
        let is_lent = sqlx::query_scalar(AssertSqlSafe(format!("SELECT {IS_LENT}")))
            .bind(self.process)
            .bind(self.began)
            .bind(&self.number);
        Ok(is_lent.fetch_optional(own).await?.unwrap_or(true))
    }

    /// The same, and the server ends the connection.
    async fn end(&self, own: &PgPool) -> Result<bool, Error> {
        let end = format!("SELECT pg_catalog.pg_terminate_backend(pid), {IS_LENT}");
        let ended: Option<(bool, bool)> = sqlx::query_as(AssertSqlSafe(end))
            .bind(self.process)
            .bind(self.began)
            .bind(&self.number)
            .fetch_optional(own)
            .await?;
        Ok(ended.is_none_or(|(_, is_lent)| is_lent))
    }
}

/// Waits for the transaction to come back from a step.
pub struct Lent {
    home: Home,
    loan: Loan,
    /// The connections of the store. Those of the application may all be lent.
    own: PgPool,
    is_back: bool,
}

pub(super) async fn lend(
    pool: &PgPool,
    own: &PgPool,
    limit: Duration,
) -> Result<(Tx, Lent), Error> {
    let mut tx = pool.begin_with(AssertSqlSafe(begin(limit))).await?;
    // `now()` is the time the transaction began.
    let (process, began, number) = sqlx::query_as(
        "SELECT pg_catalog.pg_backend_pid(), \
           (extract(epoch FROM pg_catalog.now()) * 1000000)::int8, \
           pg_catalog.pg_current_xact_id()::text",
    )
    .fetch_one(&mut *tx)
    .await?;
    let home = Home::default();
    let lent = Lent {
        home: home.clone(),
        loan: Loan {
            process,
            began,
            number,
        },
        own: own.clone(),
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

fn take(home: &Home) -> Option<Transaction<'static, Postgres>> {
    home.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Lent {
    pub(super) fn back(mut self) -> Result<Hold, Self> {
        let Some(tx) = take(&self.home) else {
            return Err(self);
        };
        self.is_back = true;
        Ok(Hold {
            tx,
            loan: Some(self.loan.clone()),
        })
    }

    /// The step panicked, ran out of time or kept its transaction. A statement
    /// of it may still run, and what it left on the connection is not known, so
    /// the server ends the connection; the pool opens another one.
    pub(super) async fn cut_off(mut self) -> Result<bool, Error> {
        let is_lent = self.loan.end(&self.own).await?;
        self.is_back = true;
        drop(take(&self.home));
        Ok(is_lent)
    }
}

impl Drop for Lent {
    /// The attempt was given up in the middle.
    fn drop(&mut self) {
        if self.is_back {
            return;
        }
        let (home, own, loan) = (self.home.clone(), self.own.clone(), self.loan.clone());
        let end = async move {
            if let Err(error) = loan.end(&own).await {
                tracing::warn!(?error, "the connection of a step could not be ended");
            }
            // Not before: until then the connection is in no pool.
            drop(take(&home));
        };
        // Without a runtime the process ends, and its connections with it.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(end);
        }
    }
}
