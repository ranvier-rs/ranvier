//! Journals in PostgreSQL.

mod lent;
mod names;
#[cfg(test)]
pub(crate) mod tests;

pub use lent::Tx;

use super::backend::Backend;
use super::{
    Appended, Beat, Beside, Call, Change, Changed, Changes, Ends, Head, Loaded, Result, StoreError,
    VALUE_LIMIT,
};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Request, Row as Written, Time};
use crate::machine::view::Phase;
use lent::{Hold, Lent};
use names::Names;
use serde::de::{DeserializeOwned, IntoDeserializer, value::Error as Unknown};
use serde::{Deserialize, Serialize};
use sqlx::postgres::{PgArguments, PgListener, PgPoolOptions, PgRow};
use sqlx::query::Query;
use sqlx::{AssertSqlSafe, PgConnection, PgPool, Postgres, Row, SqlSafeStr, SqlStr};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::task::AbortHandle;
use uuid::Uuid;

/// The version of the tables and the records.
const FORMAT: i32 = 1;

/// Keeps journals in PostgreSQL 15 or later, in tables whose names begin with a
/// prefix. It is cheap to clone.
///
/// It uses the pool of the application, and up to two connections of its own: to
/// hear of changes, and to say that a runner is alive while the application
/// needs its whole pool. Behind a pooler that shares connections between transactions it
/// hears nothing, and looks every five seconds.
#[derive(Clone)]
pub struct PgStore {
    pool: PgPool,
    limit: Duration,
    value_limit: usize,
    shared: Arc<Shared>,
}

struct Shared {
    sql: Sql,
    /// For the listener and the sign of life.
    own: PgPool,
    channel: String,
    changes: broadcast::Sender<Changed>,
    listener: Mutex<Option<AbortHandle>>,
    /// Definitions never change, and never go away.
    plans: Mutex<HashMap<String, Arc<Plan>>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let listener = self.listener.get_mut();
        if let Some(listener) = listener.unwrap_or_else(PoisonError::into_inner) {
            listener.abort();
        }
    }
}

impl fmt::Debug for PgStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PgStore")
    }
}

/// The error of an operation.
#[derive(Debug)]
enum Error {
    Sql(sqlx::Error),
    Slow,
    Corrupt(String),
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        Self::Sql(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        // Not its text: that may quote the value.
        Self::Corrupt(format!("a JSON text at column {}", error.column()))
    }
}

impl Error {
    /// The code of an answer of the server; nothing if there was none.
    fn code(&self) -> Option<String> {
        match self {
            Self::Sql(sqlx::Error::Database(error)) => error.code().map(Into::into),
            _ => None,
        }
    }
}

impl From<Error> for StoreError {
    fn from(error: Error) -> Self {
        match error {
            Error::Corrupt(what) => Self::Corrupt(what),
            Error::Slow => {
                tracing::warn!("the database did not answer in time");
                Self::Unavailable
            }
            Error::Sql(error) => {
                tracing::warn!(%error, "the database did not do what it was asked");
                Self::Unavailable
            }
        }
    }
}

/// Whether an answer of the server says that the connection is over: an
/// administrator ended it, or a time limit did.
fn is_farewell(code: &str) -> bool {
    code.starts_with("57P") || code.starts_with("08") || code == "25P03" || code == "25P04"
}

/// Whether the same may work at once: another transaction was in the way.
fn is_conflict(code: &str) -> bool {
    code.starts_with("40") || code == "55P03"
}

struct Sql {
    create: SqlStr,
    append: SqlStr,
    lock: SqlStr,
    request: SqlStr,
    is_written: SqlStr,
    load: SqlStr,
    ends: SqlStr,
    offer: SqlStr,
    plan: SqlStr,
    register: SqlStr,
    clear: SqlStr,
    beat: SqlStr,
    leave: SqlStr,
    claim: SqlStr,
    take_over: SqlStr,
}

/// Whoever wrote does not wait longer to tell others of it.
const LONGEST_CALL: Duration = Duration::from_secs(1);
const MILLISECONDS: &str = "(extract(epoch FROM pg_catalog.clock_timestamp()) * 1000)::int8";

impl Sql {
    fn new(names: &Names) -> Self {
        let sql = |text: &str| {
            let text = text.replace("{milliseconds}", MILLISECONDS);
            AssertSqlSafe(names.fill(&text)).into_sql_str()
        };
        // One statement each, so that a write without a transaction of its own
        // is one way to the server and back.
        let records = "
            , written AS (
              INSERT INTO {record} (execution, seq, append, at, kind, body)
              SELECT $1, last.seq + new.seq, $3, clock_timestamp(), new.kind, new.body::json
              FROM changed,
                (SELECT coalesce(max(seq), 0) AS seq FROM {record} WHERE execution = $1) AS last,
                unnest($4::text[], $5::text[]) WITH ORDINALITY AS new (kind, body, seq)
            )";
        let create = format!(
            "WITH changed AS (
              INSERT INTO {{execution}} (id, workflow, state, step, reason, stands, wake_at, runner,
                plan, position, caller, tenant, parent, started_at, updated_at, revision)
              SELECT $1, $13, $6, $7, $8, $9, to_timestamp($10::float8 / 1000), $11,
                $12, $14::json, $15::json, $16, $17, clock_timestamp(), clock_timestamp(), $2 + 1
              ON CONFLICT DO NOTHING RETURNING id
            ){records}
            SELECT FROM changed"
        );
        let append = format!(
            "WITH changed AS (
              UPDATE {{execution}} SET revision = revision + 1, state = $6, step = $7, reason = $8,
                stands = $9, wake_at = to_timestamp($10::float8 / 1000), runner = $11, plan = $12,
                position = $13::json, late = late OR $14, updated_at = clock_timestamp(),
                ended_at = CASE WHEN $15 THEN coalesce(ended_at, clock_timestamp()) END
              WHERE id = $1 AND revision = $2
                AND ($16::int8 IS NULL OR (extract(epoch FROM now()) * 1000000)::int8 = $16)
              RETURNING id
            ), woken AS (
              UPDATE {{execution}} AS parent SET revision = revision + 1,
                stands = false, wake_at = to_timestamp(0), updated_at = clock_timestamp()
              FROM changed WHERE parent.id = $18 AND parent.ended_at IS NULL
              RETURNING parent.revision
            ){records}
            SELECT (SELECT revision FROM woken),
              set_config('idle_in_transaction_session_timeout', $17, true) FROM changed"
        );
        let request = format!(
            "WITH changed AS (
              UPDATE {{execution}} SET revision = revision + 1, stands = false,
                wake_at = to_timestamp(0), updated_at = clock_timestamp()
              WHERE id = $1 AND revision = $2 RETURNING id
            ){records}
            SELECT FROM changed"
        );
        Self {
            create: sql(&create),
            append: sql(&append),
            lock: sql(
                "SELECT revision FROM {execution} WHERE id = $1 AND ended_at IS NULL FOR UPDATE",
            ),
            request: sql(&request),
            is_written: sql(
                "SELECT EXISTS (SELECT FROM {record} WHERE execution = $1 AND append = $2)",
            ),
            load: sql(
                "SELECT revision, workflow, state, step, reason, stands,
                  (extract(epoch FROM wake_at) * 1000)::int8, runner, plan, position::text,
                  ARRAY(SELECT kind FROM {record} WHERE execution = $1 ORDER BY seq),
                  ARRAY(SELECT body::text FROM {record} WHERE execution = $1 ORDER BY seq)
                FROM {execution} WHERE id = $1",
            ),
            ends: sql("SELECT r.execution, r.body::text FROM {execution} AS e
                JOIN {record} AS r ON r.execution = e.id AND r.kind = 'ended'
                WHERE e.id = ANY ($1) AND e.ended_at IS NOT NULL"),
            offer: sql(
                "INSERT INTO {plan} (fingerprint, workflow, version, plan, first_at, offered_at)
                SELECT fingerprint, workflow, version, plan::json, clock_timestamp(), clock_timestamp()
                FROM unnest($1::text[], $2::text[], $3::text[], $4::text[])
                  AS new (fingerprint, workflow, version, plan)
                ON CONFLICT DO NOTHING",
            ),
            plan: sql("SELECT plan::text FROM {plan} WHERE fingerprint = $1"),
            register: sql(
                "INSERT INTO {runner} (id, name, seen_at, plans) VALUES ($1, $2, clock_timestamp(), $3)
                ON CONFLICT (id) DO UPDATE SET seen_at = excluded.seen_at, plans = excluded.plans",
            ),
            clear: sql("DELETE FROM {runner} WHERE seen_at < clock_timestamp() - interval '1 day'"),
            beat: sql(
                "WITH seen AS (
                  UPDATE {runner} SET seen_at = clock_timestamp() WHERE id = $1 RETURNING id
                )
                SELECT {milliseconds}, coalesce(own.ids, '{}'), coalesce(own.revisions, '{}')
                FROM seen, (
                  SELECT array_agg(id ORDER BY id) AS ids, array_agg(revision ORDER BY id) AS revisions
                  FROM {execution} WHERE runner = $1
                ) AS own",
            ),
            leave: sql("DELETE FROM {runner} WHERE id = $1"),
            claim: sql(
                "SELECT id FROM {execution}
                WHERE runner IS NULL AND ended_at IS NULL AND wake_at <= clock_timestamp()
                  AND plan = ANY ((SELECT plans FROM {runner} WHERE id = $1)::text[])
                  AND id <> ALL ($2)
                ORDER BY wake_at LIMIT 1 FOR UPDATE SKIP LOCKED",
            ),
            take_over: sql(
                "SELECT e.id FROM {execution} AS e
                WHERE e.runner IS NOT NULL AND e.ended_at IS NULL
                  AND e.plan = ANY ((SELECT plans FROM {runner} WHERE id = $1)::text[])
                  AND e.id <> ALL ($2)
                  AND NOT EXISTS (SELECT FROM {runner} AS r WHERE r.id = e.runner
                    AND r.seen_at > clock_timestamp() - $3 * interval '1 millisecond')
                LIMIT 1 FOR UPDATE OF e SKIP LOCKED",
            ),
        }
    }
}

impl PgStore {
    /// Opens the tables with this prefix: `app`, or `ops.app` for tables in the
    /// schema `ops`. It creates nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotInitialized`] if there are no such tables,
    /// [`StoreError::Format`] if another version of Ranvier made them,
    /// [`StoreError::Prefix`] if the prefix is not a name.
    pub async fn open(pool: PgPool, prefix: &str) -> Result<Self> {
        let mut names = Names::read(prefix).map_err(StoreError::Prefix)?;
        let limit = Duration::from_secs(10);
        // The schema is asked for once. A step may change where the names of its
        // connection are looked up, and the journal must not follow.
        let schema = "SELECT n.nspname::text FROM pg_catalog.pg_class AS c
            JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace
            WHERE c.oid = pg_catalog.to_regclass($1)";
        let table = names.table("format");
        let schema = sqlx::query_scalar::<_, String>(schema)
            .bind(&table)
            .fetch_optional(&pool);
        names.schema = Some(
            in_time(limit, schema)
                .await?
                .ok_or(StoreError::NotInitialized)?,
        );
        let version = names.fill("SELECT version FROM {format}");
        let version = sqlx::query_scalar(AssertSqlSafe(version)).fetch_optional(&pool);
        match in_time(limit, version).await? {
            Some(FORMAT) => {}
            Some(found) => return Err(StoreError::Format { found }),
            None => return Err(StoreError::NotInitialized),
        }
        let own = PgPoolOptions::new()
            .max_connections(2)
            .connect_lazy_with((*pool.connect_options()).clone());
        Ok(Self {
            pool,
            limit,
            value_limit: VALUE_LIMIT,
            shared: Arc::new(Shared {
                sql: Sql::new(&names),
                own,
                channel: names.channel(),
                changes: broadcast::channel(1024).0,
                listener: Mutex::default(),
                plans: Mutex::default(),
            }),
        })
    }

    /// Creates the tables if there are none, and opens them. It can be called
    /// again and by many processes at the same time.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub async fn create(pool: PgPool, prefix: &str) -> Result<Self> {
        let sql = Self::schema_sql(prefix)?;
        let create = async {
            let mut tx = pool.begin().await?;
            // Two that create a table at the same time come into each other's way.
            sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
                .bind("ranvier")
                .execute(&mut *tx)
                .await?;
            sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *tx).await?;
            tx.commit().await
        };
        in_time(Duration::from_secs(60), create).await?;
        Self::open(pool, prefix).await
    }

    /// The SQL that creates the tables, for the migrations of an application.
    ///
    /// # Errors
    ///
    /// If the prefix is not a name.
    pub fn schema_sql(prefix: &str) -> Result<String> {
        let names = Names::read(prefix).map_err(StoreError::Prefix)?;
        Ok(names.fill(include_str!("schema.sql")))
    }

    /// The time limit of one operation, 10 seconds if not set.
    #[must_use]
    pub fn timeout(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    /// The largest value, as JSON, in bytes: 1 MiB if not set. All values of an
    /// execution are read when it goes on, so keep large things elsewhere and
    /// their place in the value. Values that are there already can be read.
    #[must_use]
    pub fn value_limit(self, bytes: usize) -> Self {
        Self {
            value_limit: bytes,
            ..self
        }
    }

    fn known(&self, fingerprint: &str) -> Option<Arc<Plan>> {
        let plans = self.shared.plans.lock();
        let plans = plans.unwrap_or_else(PoisonError::into_inner);
        plans.get(fingerprint).cloned()
    }

    fn remember(&self, fingerprint: String, plan: Arc<Plan>) {
        let plans = self.shared.plans.lock();
        let mut plans = plans.unwrap_or_else(PoisonError::into_inner);
        plans.insert(fingerprint, plan);
    }

    /// Writes definitions down, unless they are there.
    async fn offer(&self, pool: &PgPool, plans: &[Arc<Plan>]) -> Result<()> {
        let new: Vec<_> = plans
            .iter()
            .map(|plan| (plan.fingerprint(), plan))
            .filter(|(fingerprint, _)| self.known(fingerprint).is_none())
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let texts: std::result::Result<Vec<_>, _> = new
            .iter()
            .map(|(_, plan)| serde_json::to_string(&***plan))
            .collect();
        let of = |text: fn(&Plan) -> Option<String>| -> Vec<_> {
            new.iter().map(|(_, plan)| text(plan)).collect()
        };
        let offer = sqlx::query(self.shared.sql.offer.clone())
            .bind(new.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>())
            .bind(of(|plan| Some(plan.name.clone())))
            .bind(of(|plan| plan.version.clone()))
            .bind(texts.map_err(Error::from)?)
            .execute(pool);
        in_time(self.limit, offer).await?;
        for (fingerprint, plan) in new {
            self.remember(fingerprint, plan.clone());
        }
        Ok(())
    }

    /// The first write of an execution, in a transaction of the application.
    /// False if there is one with this id.
    pub(crate) async fn append_in(&self, tx: &mut PgConnection, change: &Change) -> Result<bool> {
        if let Some(plan) = &change.birth {
            // Not with the pool of the application: whoever holds its last
            // connection may be waiting for this.
            let own = &self.shared.own;
            self.offer(own, std::slice::from_ref(plan)).await?;
        }
        let write = self.query(change, None).map_err(StoreError::from)?;
        let written = in_time(self.limit, write.fetch_optional(tx)).await?;
        Ok(written.is_some())
    }

    pub(crate) async fn load_in(&self, tx: &mut PgConnection, id: &str) -> Result<Option<Loaded>> {
        let load = sqlx::query(self.shared.sql.load.clone()).bind(id);
        let row = in_time(self.limit, load.fetch_optional(tx)).await?;
        Ok(row.map(|row| loaded(id, &row)).transpose()?)
    }

    /// Writes a change, and gives the other executions that changed with it and
    /// their revisions.
    async fn write(
        &self,
        hold: Option<Hold>,
        change: &Change,
    ) -> Result<(Appended<Hold>, Vec<(String, u64)>), Error> {
        let loan = hold.as_ref().and_then(|hold| hold.loan.clone());
        let query = self.query(change, loan.as_ref().map(|loan| loan.began))?;
        let begin = async || {
            let begin = AssertSqlSafe(lent::begin(self.limit));
            let tx = self.pool.begin_with(begin).await?;
            Ok::<_, Error>(Hold { tx, loan: None })
        };
        let cancels = |beside: &Beside| matches!(beside, Beside::Cancel { .. });
        let mut hold = match hold {
            // It has the lock of this execution, which comes last.
            Some(hold) if loan.is_none() && change.beside.iter().any(cancels) => {
                hold.tx.rollback().await?;
                begin().await?
            }
            Some(hold) => hold,
            None if !change.beside.is_empty() => begin().await?,
            None => {
                let written = query.fetch_optional(&self.pool).await?;
                return Ok(match written {
                    Some(row) => {
                        let woken = woken(change, &row)?;
                        (Appended::Written, woken.into_iter().collect())
                    }
                    None => (Appended::Changed(None), Vec::new()),
                });
            }
        };
        let is_apart = loan.is_some() && !change.beside.is_empty();
        let written = async {
            if is_apart {
                sqlx::raw_sql("SAVEPOINT beside")
                    .execute(&mut *hold.tx)
                    .await?;
            }
            let mut told = Vec::new();
            for beside in &change.beside {
                told.extend(
                    self.write_beside(&mut hold.tx, change.write, beside)
                        .await?,
                );
            }
            let row = query.fetch_optional(&mut *hold.tx).await?;
            Ok::<_, Error>(match row {
                Some(row) => {
                    told.extend(woken(change, &row)?);
                    Some(told)
                }
                None => None,
            })
        };
        let written = written.await;
        if let Ok(Some(told)) = written {
            hold.tx.commit().await?;
            return Ok((Appended::Written, told));
        }
        // It did nothing, or it failed: that can be because of what the step did
        // to its transaction.
        if let Some(loan) = loan
            && !loan.is_open(&self.shared.own).await?
        {
            return Ok((Appended::Escaped, Vec::new()));
        }
        written?;
        if is_apart {
            let back = sqlx::raw_sql("ROLLBACK TO SAVEPOINT beside");
            back.execute(&mut *hold.tx).await?;
        }
        Ok((Appended::Changed(Some(hold)), Vec::new()))
    }

    async fn write_beside(
        &self,
        tx: &mut PgConnection,
        write: Uuid,
        beside: &Beside,
    ) -> Result<Option<(String, u64)>, Error> {
        let sql = &self.shared.sql;
        match beside {
            Beside::Start(child) => {
                let started = self.query(child, None)?.fetch_optional(tx).await?;
                let taken = || Error::Corrupt("a child is there already".to_owned());
                started.ok_or_else(taken)?;
                Ok(Some((child.id.clone(), child.expect + 1)))
            }
            Beside::Cancel { id, by } => {
                // First the lock: what is written while this waits for it is not
                // seen by the same statement.
                let lock = sqlx::query_scalar::<_, i64>(sql.lock.clone()).bind(id);
                let Some(revision) = lock.fetch_optional(&mut *tx).await? else {
                    return Ok(None);
                };
                let row = Record::Requested {
                    what: Request::Cancel,
                    by: by.clone(),
                };
                let row = row.row()?;
                sqlx::query(sql.request.clone())
                    .bind(id)
                    .bind(revision)
                    .bind(write)
                    .bind(vec![row.kind])
                    .bind(vec![row.body.text().to_owned()])
                    .execute(tx)
                    .await?;
                Ok(Some((id.clone(), u64::try_from(revision).unwrap_or(0) + 1)))
            }
        }
    }

    /// The statement of a write. `began` is when the transaction it is to be a
    /// part of has begun, if a step had it.
    fn query(
        &self,
        change: &Change,
        began: Option<i64>,
    ) -> Result<Query<'static, Postgres, PgArguments>, Error> {
        let (mut kinds, mut bodies) = (Vec::new(), Vec::new());
        for record in &change.records {
            let row = record.row()?;
            kinds.push(row.kind);
            bodies.push(row.body.text().to_owned());
        }
        let sql = &self.shared.sql;
        let (head, birth) = (&change.head, &change.birth);
        let text = if birth.is_some() {
            &sql.create
        } else {
            &sql.append
        };
        let query = sqlx::query(text.clone())
            .bind(&change.id)
            .bind(i64::try_from(change.expect).unwrap_or(i64::MAX))
            .bind(change.write)
            .bind(kinds)
            .bind(bodies)
            .bind(word(&head.phase)?)
            .bind(&head.step)
            .bind(head.reason.as_deref().map(column))
            .bind(head.stands)
            .bind(head.wake_at.map(|time| time.0))
            .bind(head.owner)
            .bind(&head.plan);
        let positions = serde_json::to_string(&head.positions)?;
        Ok(match (birth, change.records.first()) {
            (Some(plan), Some(Record::Started(started))) => query
                .bind(&plan.name)
                .bind(positions)
                .bind(serde_json::to_string(&started.caller)?)
                .bind(started.caller.tenant.as_deref().map(column))
                .bind(&started.parent),
            (Some(_), _) => return Err(Error::Corrupt("it has no start".to_owned())),
            (None, _) => {
                let is_late = |record: &Record| matches!(record, Record::Late { .. });
                query
                    .bind(positions)
                    .bind(change.records.iter().any(is_late))
                    .bind(head.phase.has_ended())
                    .bind(began)
                    .bind(self.limit.as_millis().max(1).to_string())
                    .bind(&change.wakes)
            }
        })
    }

    /// Tells everybody of writes, here and elsewhere. Not in the transaction of
    /// the write: PostgreSQL commits the transactions with a `NOTIFY` one after
    /// the other, each with its wait for the disk.
    pub(crate) async fn tell(&self, written: &[(&str, u64, Call)]) {
        let words = |&(id, revision, calls): &(&str, u64, Call)| match calls {
            Call::Nobody => None,
            Call::Waiters => Some(format!("{revision} waiters {id}")),
            Call::Runners => Some(format!("{revision} runners {id}")),
        };
        let words: Vec<_> = written.iter().filter_map(words).collect();
        if !words.is_empty() {
            let call =
                "SELECT pg_catalog.pg_notify($1, word) FROM pg_catalog.unnest($2::text[]) AS word";
            let call = sqlx::query(call)
                .bind(&self.shared.channel)
                .bind(words)
                .execute(&self.pool);
            if let Err(error) = in_time(self.limit.min(LONGEST_CALL), call).await {
                tracing::debug!(?error, "other processes were not told of a write");
            }
        }
        for &(id, revision, calls) in written {
            _ = self.shared.changes.send(Changed::One {
                id: id.into(),
                revision,
                calls,
            });
        }
    }

    async fn look(&self, hold: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>, Error> {
        let query = sqlx::query(self.shared.sql.load.clone()).bind(id);
        let row = match hold {
            Some(hold) => query.fetch_optional(&mut *hold.tx).await?,
            None => query.fetch_optional(&self.pool).await?,
        };
        row.map(|row| loaded(id, &row)).transpose()
    }

    async fn find(
        &self,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, Hold)>, Error> {
        let sql = &self.shared.sql;
        let begin = AssertSqlSafe(lent::begin(self.limit));
        let mut tx = self.pool.begin_with(begin).await?;
        let free = sqlx::query_scalar::<_, String>(sql.claim.clone())
            .bind(runner)
            .bind(except);
        let mut id = free.fetch_optional(&mut *tx).await?;
        if id.is_none() {
            let dead = sqlx::query_scalar(sql.take_over.clone())
                .bind(runner)
                .bind(except)
                .bind(i64::try_from(dead_after.as_millis()).unwrap_or(i64::MAX));
            id = dead.fetch_optional(&mut *tx).await?;
        }
        let Some(id) = id else {
            tx.rollback().await?;
            return Ok(None);
        };
        let mut hold = Hold { tx, loan: None };
        // After the lock: the journal cannot change any more.
        let loaded = self.look(Some(&mut hold), &id).await?;
        Ok(loaded.map(|loaded| (loaded, hold)))
    }
}

/// The parent that changed with this write, and its revision.
fn woken(change: &Change, row: &PgRow) -> Result<Option<(String, u64)>, Error> {
    let Some(parent) = &change.wakes else {
        return Ok(None);
    };
    let revision: Option<i64> = row.try_get(0)?;
    let revision = revision.map(|revision| u64::try_from(revision).unwrap_or(0));
    Ok(revision.map(|revision| (parent.clone(), revision)))
}

fn loaded(id: &str, row: &PgRow) -> Result<Loaded, Error> {
    let kinds: Vec<String> = row.try_get(10)?;
    let bodies: Vec<String> = row.try_get(11)?;
    let (mut records, mut unread) = (Vec::with_capacity(kinds.len()), None);
    for (kind, body) in kinds.into_iter().zip(bodies) {
        let record = json(&body).and_then(|body| Ok(Record::from_row(&Written { kind, body })?));
        match record {
            Ok(record) => records.push(record),
            // Whoever claims it sets it aside; an error here would come before
            // every other execution, again and again.
            Err(Error::Corrupt(why)) => {
                unread = Some(why);
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(Loaded {
        id: id.to_owned(),
        revision: u64::try_from(row.try_get::<i64, _>(0)?).unwrap_or(0),
        workflow: row.try_get(1)?,
        head: Head {
            phase: phase(row.try_get(2)?)?,
            step: row.try_get(3)?,
            reason: row.try_get(4)?,
            stands: row.try_get(5)?,
            wake_at: row.try_get::<Option<i64>, _>(6)?.map(Time),
            owner: row.try_get(7)?,
            plan: row.try_get(8)?,
            positions: json(row.try_get(9)?)?,
        },
        records,
        unread,
    })
}

fn json<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    Ok(serde_json::from_str(text)?)
}

/// A text as a column can have it: without the NUL that only JSON can write. The
/// journal has it unchanged.
fn column(text: &str) -> String {
    text.replace('\0', "\u{fffd}")
}

/// The text of a variant without fields.
fn word(value: &impl Serialize) -> Result<String, Error> {
    let text = serde_json::to_string(value)?;
    Ok(text.trim_matches('"').to_owned())
}

fn phase(text: &str) -> Result<Phase, Error> {
    let phase: Result<_, Unknown> = Phase::deserialize(text.into_deserializer());
    phase.map_err(|_| Error::Corrupt(format!("the state {text:?}")))
}

async fn in_time<T, E: Into<Error>>(
    limit: Duration,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, Error> {
    match tokio::time::timeout(limit, operation).await {
        Ok(result) => result.map_err(Into::into),
        Err(_) => Err(Error::Slow),
    }
}

impl Backend for PgStore {
    type Hold = Hold;
    type Lent = Lent;

    async fn append(&self, hold: Option<Hold>, change: &Change) -> Result<Appended<Hold>> {
        let births = change.beside.iter().filter_map(|beside| match beside {
            Beside::Start(child) => child.birth.clone(),
            Beside::Cancel { .. } => None,
        });
        let births: Vec<_> = births.chain(change.birth.clone()).collect();
        self.offer(&self.pool, &births).await?;
        match in_time(self.limit, self.write(hold, change)).await {
            Ok((Appended::Written, others)) => {
                let others = others
                    .iter()
                    .map(|(id, revision)| (&**id, *revision, Call::Runners));
                let own = (&*change.id, change.expect + 1, change.calls);
                self.tell(&others.chain([own]).collect::<Vec<_>>()).await;
                Ok(Appended::Written)
            }
            Ok((appended, _)) => Ok(appended),
            Err(error) => match error.code() {
                // An answer, so that surely nothing was written.
                Some(code) if !is_farewell(&code) => {
                    tracing::warn!(execution = change.id, code, "a write was refused");
                    let conflict = is_conflict(&code);
                    Ok(Appended::RolledBack { code, conflict })
                }
                _ => Err(error.into()),
            },
        }
    }

    fn lends(&self) -> bool {
        true
    }

    async fn lend(&self, limit: Duration) -> Result<(Tx, Lent)> {
        // The result is written in the same transaction, after the step.
        let limit = limit.saturating_add(self.limit);
        let lend = lent::lend(&self.pool, &self.shared.own, limit);
        Ok(in_time(self.limit, lend).await?)
    }

    fn back(&self, lent: Lent) -> Result<Hold, Lent> {
        lent.back()
    }

    async fn roll_back(&self, hold: Hold) -> Result<bool> {
        let roll_back = async {
            let is_open = match &hold.loan {
                Some(loan) => loan.is_open(&self.shared.own).await?,
                None => true,
            };
            hold.tx.rollback().await?;
            Ok::<_, Error>(is_open)
        };
        Ok(in_time(self.limit, roll_back).await?)
    }

    async fn cut_off(&self, lent: Lent) -> Result<bool> {
        Ok(in_time(self.limit, lent.cut_off()).await?)
    }

    async fn is_written(&self, id: &str, write: Uuid) -> Result<bool> {
        let query = sqlx::query_scalar(self.shared.sql.is_written.clone());
        let query = query.bind(id).bind(write).fetch_one(&self.pool);
        Ok(in_time(self.limit, query).await?)
    }

    async fn load(&self, hold: Option<&mut Hold>, id: &str) -> Result<Option<Loaded>> {
        Ok(in_time(self.limit, self.look(hold, id)).await?)
    }

    async fn ends(&self, hold: Option<&mut Hold>, ids: &[String]) -> Result<Ends> {
        let query = sqlx::query_as(self.shared.sql.ends.clone()).bind(ids);
        let find = async {
            match hold {
                Some(hold) => query.fetch_all(&mut *hold.tx).await,
                None => query.fetch_all(&self.pool).await,
            }
        };
        let rows: Vec<(String, String)> = in_time(self.limit, find).await?;
        let end = |(id, body): (String, String)| Ok((id, json(&body)?));
        rows.into_iter().map(end).collect::<Result<_>>().map(Ends)
    }

    async fn plan(&self, hold: Option<&mut Hold>, fingerprint: &str) -> Result<Option<Arc<Plan>>> {
        if let Some(plan) = self.known(fingerprint) {
            return Ok(Some(plan));
        }
        let query = sqlx::query_scalar(self.shared.sql.plan.clone()).bind(fingerprint);
        let find = async {
            match hold {
                Some(hold) => query.fetch_optional(&mut *hold.tx).await,
                None => query.fetch_optional(&self.pool).await,
            }
        };
        let text: Option<String> = in_time(self.limit, find).await?;
        let Some(text) = text else {
            return Ok(None);
        };
        let plan: Arc<Plan> = Arc::new(json(&text)?);
        self.remember(fingerprint.to_owned(), plan.clone());
        Ok(Some(plan))
    }

    async fn register(&self, runner: Uuid, name: &str, plans: &[Arc<Plan>]) -> Result<()> {
        self.offer(&self.pool, plans).await?;
        let sql = &self.shared.sql;
        let fingerprints: Vec<_> = plans.iter().map(|plan| plan.fingerprint()).collect();
        let register = async {
            sqlx::query(sql.clear.clone()).execute(&self.pool).await?;
            sqlx::query(sql.register.clone())
                .bind(runner)
                .bind(name)
                .bind(fingerprints)
                .execute(&self.pool)
                .await
        };
        in_time(self.limit, register).await?;
        Ok(())
    }

    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        let query = sqlx::query_as(self.shared.sql.beat.clone()).bind(runner);
        let seen: Option<(i64, Vec<String>, Vec<i64>)> =
            in_time(self.limit, query.fetch_optional(&self.shared.own)).await?;
        Ok(seen.map(|(now, ids, revisions)| {
            let revisions = revisions
                .into_iter()
                .map(|it| u64::try_from(it).unwrap_or(0));
            Beat {
                now: Time(now),
                owned: ids.into_iter().zip(revisions).collect(),
            }
        }))
    }

    async fn leave(&self, runner: Uuid) -> Result<()> {
        let query = sqlx::query(self.shared.sql.leave.clone()).bind(runner);
        in_time(self.limit, query.execute(&self.pool)).await?;
        Ok(())
    }

    async fn claim(
        &self,
        runner: Uuid,
        dead_after: Duration,
        except: &[String],
    ) -> Result<Option<(Loaded, Hold)>> {
        Ok(in_time(self.limit, self.find(runner, dead_after, except)).await?)
    }

    fn changes(&self) -> Changes {
        let listener = self.shared.listener.lock();
        let mut listener = listener.unwrap_or_else(PoisonError::into_inner);
        listener.get_or_insert_with(|| {
            let listen = listen(
                self.shared.own.clone(),
                self.shared.channel.clone(),
                self.shared.changes.clone(),
            );
            tokio::spawn(listen).abort_handle()
        });
        self.shared.changes.subscribe()
    }

    fn value_limit(&self) -> usize {
        self.value_limit
    }
}

fn heard_of(call: &str) -> Option<Changed> {
    let mut words = call.splitn(3, ' ');
    Some(Changed::One {
        revision: words.next()?.parse().ok()?,
        calls: match words.next()? {
            "waiters" => Call::Waiters,
            _ => Call::Runners,
        },
        id: words.next()?.into(),
    })
}

/// Hears of the writes of other processes.
async fn listen(own: PgPool, channel: String, changes: broadcast::Sender<Changed>) {
    loop {
        let heard = async {
            let mut listener = PgListener::connect_with(&own).await?;
            listener.listen(&channel).await?;
            _ = changes.send(Changed::Anything);
            loop {
                let heard = listener.recv().await?;
                if let Some(changed) = heard_of(heard.payload()) {
                    _ = changes.send(changed);
                }
            }
        };
        let heard: std::result::Result<(), sqlx::Error> = heard.await;
        if let Err(error) = heard {
            tracing::warn!(%error, "does not hear of changes, and looks from time to time");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
