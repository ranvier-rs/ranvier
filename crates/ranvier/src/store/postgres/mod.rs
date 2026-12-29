//! Journals in PostgreSQL.

mod lent;
mod names;
#[cfg(test)]
pub(crate) mod tests;

pub use lent::Tx;

use super::backend::Backend;
use super::{
    Appended, Beat, Beside, Birth, Call, Change, Changed, Changes, Ended, Head, Loaded, PAGE,
    Result, Rules, StoreError, Stranger, Troubled,
};
use crate::alive::Sign;
use crate::caller::Actor;
use crate::codec::Codec;
use crate::look::{Filter, Summary};
use crate::machine::plan::Plan;
use crate::machine::record::{Record, Request, Row as Written, Time};
use crate::machine::view::Phase;
use crate::mode::{Mode, Setting};
use crate::schedule::{Advance, Entry};
use lent::{Hold, Lent};
use names::Names;
use serde::Serialize;
use serde::de::{DeserializeOwned, IntoDeserializer, value::Error as Unknown};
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

/// The version of the tables and the records. It counts from the first version
/// that is published: tables of an earlier commit are to be made anew.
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
    rules: Rules,
    shared: Arc<Shared>,
}

struct Shared {
    sql: Sql,
    /// For the listener and the sign of life.
    own: PgPool,
    channel: String,
    lock: i64,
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
    accept: SqlStr,
    accept_now: SqlStr,
    mode: SqlStr,
    set_mode: SqlStr,
    lock: SqlStr,
    request: SqlStr,
    is_written: SqlStr,
    load: SqlStr,
    ends: SqlStr,
    offer: SqlStr,
    prefer: SqlStr,
    is_later: SqlStr,
    require_encryption: SqlStr,
    told: SqlStr,
    troubled: SqlStr,
    purge: SqlStr,
    schedules: SqlStr,
    new_schedule: SqlStr,
    advance: SqlStr,
    hold: SqlStr,
    delete: SqlStr,
    list: SqlStr,
    times: SqlStr,
    plan: SqlStr,
    register: SqlStr,
    runners: SqlStr,
    clear: SqlStr,
    beat: SqlStr,
    leave: SqlStr,
    claim: SqlStr,
    take_over: SqlStr,
    stranger: SqlStr,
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
            "WITH store AS (SELECT $18 OR mode = 'open' AS accepts,
              $19 OR NOT encryption_required AS is_sealed FROM {{format}}),
            changed AS (
              INSERT INTO {{execution}} (id, workflow, state, step, reason, stands, wake_at, runner,
                plan, position, caller, tenant, parent, started_at, updated_at, revision)
              SELECT $1, $13, $6, $7, $8, $9, to_timestamp($10::float8 / 1000), $11,
                $12, $14::json, $15::json, $16, $17, clock_timestamp(), clock_timestamp(), $2 + 1
              FROM store WHERE accepts AND is_sealed
              ON CONFLICT DO NOTHING RETURNING id
            ){records}
            SELECT accepts, is_sealed, EXISTS (SELECT FROM changed) FROM store"
        );
        let append = format!(
            "WITH changed AS (
              UPDATE {{execution}} SET revision = revision + 1, state = $6, step = $7, reason = $8,
                stands = $9, wake_at = to_timestamp($10::float8 / 1000), runner = $11, plan = $12,
                position = $13::json, late = late OR $14, trouble = trouble + $19, updated_at = clock_timestamp(),
                troubled_at = CASE WHEN $19 > 0 THEN clock_timestamp() ELSE troubled_at END,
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
            // One statement before the mode is read: whoever had the lock may
            // have changed it. A transaction that sees the past does so still,
            // and has to be told.
            accept: sql(
                "SELECT pg_catalog.current_setting('transaction_isolation'),
                  pg_catalog.pg_advisory_xact_lock_shared($1)::text",
            ),
            accept_now: sql("SELECT FROM {format} FOR SHARE"),
            mode: sql("SELECT mode, mode_by::text, mode_reason,
                (extract(epoch FROM mode_at) * 1000)::int8, encryption_required FROM {format}"),
            require_encryption: sql("UPDATE {format} SET encryption_required = true"),
            told: sql("UPDATE {execution} SET told = $2 WHERE id = $1 AND told < $2"),
            troubled: sql("SELECT id, trouble FROM {execution}
                WHERE trouble > told AND id > $2
                  AND troubled_at >= (SELECT min(first_at) FROM {plan} WHERE workflow = $1)
                ORDER BY id LIMIT $3"),
            // A root is what no other execution waits for. It goes with all that
            // belongs to it, or stays with it.
            purge: sql(
                "WITH RECURSIVE root AS (
                  SELECT id FROM {execution} AS e
                  WHERE id > $1 AND workflow = $2
                    AND ended_at < now() - $3 * interval '1 millisecond'
                    AND ($4::text IS NULL OR tenant = $4)
                    AND NOT EXISTS (SELECT FROM {execution} AS p WHERE p.id = e.parent)
                  ORDER BY id LIMIT $5 FOR UPDATE SKIP LOCKED
                ), tree AS (
                  SELECT id, id AS root FROM root
                  UNION ALL
                  SELECT e.id, tree.root FROM {execution} AS e JOIN tree ON e.parent = tree.id
                ), held AS (
                  -- As they are once whoever writes to them now is done.
                  SELECT tree.root, e.late OR e.ended_at IS NULL AS stays
                  FROM tree JOIN {execution} AS e USING (id) FOR UPDATE OF e
                ), stays AS (
                  SELECT root FROM held WHERE stays
                ), gone AS (
                  DELETE FROM {execution} AS e USING tree
                  WHERE e.id = tree.id AND tree.root NOT IN (SELECT root FROM stays)
                  RETURNING e.id
                ), records AS (
                  DELETE FROM {record} AS r USING gone WHERE r.execution = gone.id
                )
                SELECT (SELECT max(id) FROM root), (SELECT count(*) FROM gone)",
            ),
            schedules: sql(
                "SELECT name, workflow, rule::text, fingerprint,
                  (extract(epoch FROM next_at) * 1000)::int8, held, held_by::text, held_reason, last,
                  skipped,
                  EXISTS (SELECT FROM {runner} WHERE fingerprint = ANY (schedules)
                    AND seen_at > clock_timestamp() - $1 * interval '1 millisecond'),
                  EXISTS (SELECT FROM {execution} WHERE id = last AND ended_at IS NULL)
                FROM {schedule} ORDER BY name",
            ),
            new_schedule: sql(
                "INSERT INTO {schedule} (name, workflow, rule, fingerprint, next_at, last)
                VALUES ($1, $2, $3::json, $4, to_timestamp($5::float8 / 1000), $6)
                ON CONFLICT DO NOTHING",
            ),
            advance: sql(
                "UPDATE {schedule} SET workflow = $2, rule = $3::json, fingerprint = $4,
                  next_at = to_timestamp($5::float8 / 1000), last = coalesce($6, last),
                  skipped = skipped + $7
                WHERE name = $1 AND NOT held AND fingerprint = $8
                  AND (extract(epoch FROM next_at) * 1000)::int8 IS NOT DISTINCT FROM $9",
            ),
            hold: sql(
                "UPDATE {schedule} SET held = $3::text IS NOT NULL, held_by = $2::json, held_reason = $3,
                  next_at = CASE WHEN held AND $3::text IS NULL THEN NULL ELSE next_at END
                WHERE name = $1",
            ),
            delete: sql(
                "DELETE FROM {schedule} WHERE name = $1 AND NOT EXISTS (
                  SELECT FROM {runner} WHERE fingerprint = ANY (schedules)
                    AND seen_at > clock_timestamp() - $2 * interval '1 millisecond')",
            ),
            set_mode: sql("UPDATE {format} SET mode = $1, mode_by = $2::json, mode_reason = $3,
                mode_at = clock_timestamp()"),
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
                  ARRAY(SELECT body::text FROM {record} WHERE execution = $1 ORDER BY seq),
                  (extract(epoch FROM started_at) * 1000)::int8,
                  (extract(epoch FROM updated_at) * 1000)::int8,
                  (extract(epoch FROM ended_at) * 1000)::int8
                FROM {execution} WHERE id = $1",
            ),
            ends: sql("SELECT r.execution, r.body::text, r.seq, s.body ->> 'key' FROM {execution} AS e
                JOIN {record} AS r ON r.execution = e.id AND r.kind = 'ended'
                JOIN {record} AS s ON s.execution = e.id AND s.seq = 1
                WHERE e.id = ANY ($1) AND e.ended_at IS NOT NULL"),
            offer: sql(
                "INSERT INTO {plan} (fingerprint, workflow, version, plan, first_at, offered_at)
                SELECT fingerprint, workflow, version, plan::json, clock_timestamp(),
                  greatest(clock_timestamp(), (SELECT max(offered_at) + interval '1 microsecond'
                    FROM {plan} AS p WHERE p.workflow = new.workflow))
                FROM unnest($1::text[], $2::text[], $3::text[], $4::text[])
                  AS new (fingerprint, workflow, version, plan)
                ON CONFLICT DO NOTHING",
            ),
            prefer: sql(
                "INSERT INTO {plan} (fingerprint, workflow, version, plan, first_at, offered_at)
                VALUES ($1, $2, $3, $4::json, clock_timestamp(),
                  greatest(clock_timestamp(), (SELECT max(offered_at) + interval '1 microsecond'
                    FROM {plan} WHERE workflow = $2)))
                ON CONFLICT (fingerprint) DO UPDATE SET offered_at = excluded.offered_at",
            ),
            is_later: sql(
                "SELECT coalesce((SELECT offered_at FROM {plan} WHERE fingerprint = $1)
                  > (SELECT offered_at FROM {plan} WHERE fingerprint = $2), true)",
            ),
            list: sql(
                "SELECT json_build_object('id', id, 'workflow', workflow, 'state', state,
                  'step', step, 'reason', reason, 'caller', caller, 'tenant', tenant,
                  'parent', parent, 'revision', revision,
                  'started_at', (extract(epoch FROM started_at) * 1000)::int8,
                  'updated_at', (extract(epoch FROM updated_at) * 1000)::int8,
                  'ended_at', (extract(epoch FROM ended_at) * 1000)::int8)::text
                FROM {execution} WHERE id > $1 AND (NOT $2 OR ended_at IS NULL)
                  AND ($3::text IS NULL OR workflow = $3) AND ($4::text IS NULL OR state = $4)
                  AND ($5::text IS NULL OR tenant = $5) AND ($6::text IS NULL OR tenant = $6)
                  AND ($7::text IS NULL OR parent = $7)
                  AND ($8::int8 IS NULL
                    OR updated_at <= clock_timestamp() - $8 * interval '1 millisecond')
                ORDER BY id LIMIT $9",
            ),
            times: sql("SELECT (extract(epoch FROM at) * 1000)::int8 FROM {record}
                WHERE execution = $1 ORDER BY seq"),
            plan: sql("SELECT plan::text FROM {plan} WHERE fingerprint = $1"),
            register: sql(
                "INSERT INTO {runner} (id, name, seen_at, plans, schedules)
                VALUES ($1, $2, clock_timestamp(), $3, $4)
                ON CONFLICT (id) DO UPDATE SET seen_at = excluded.seen_at, plans = excluded.plans,
                  schedules = excluded.schedules",
            ),
            runners: sql(
                "SELECT name, (extract(epoch FROM seen_at) * 1000)::int8, plans FROM {runner}
                WHERE seen_at > clock_timestamp() - $1 * interval '1 millisecond' ORDER BY name",
            ),
            clear: sql("DELETE FROM {runner} WHERE seen_at < clock_timestamp() - interval '1 day'"),
            beat: sql(
                "WITH seen AS (
                  UPDATE {runner} SET seen_at = clock_timestamp() WHERE id = $1 RETURNING id
                )
                SELECT {milliseconds}, coalesce(own.ids, '{}'), coalesce(own.revisions, '{}'), mode
                FROM seen, {format}, (
                  SELECT array_agg(id ORDER BY id) AS ids, array_agg(revision ORDER BY id) AS revisions
                  FROM {execution} WHERE runner = $1
                ) AS own",
            ),
            leave: sql("DELETE FROM {runner} WHERE id = $1"),
            // `now()` can be looked up in the index, another clock cannot. The
            // transaction has just begun.
            claim: sql(
                "SELECT id FROM {execution}
                WHERE runner IS NULL AND ended_at IS NULL AND wake_at <= now()
                  AND (SELECT mode FROM {format}) <> 'stopped'
                  AND plan = ANY ((SELECT plans FROM {runner} WHERE id = $1)::text[])
                  AND id <> ALL ($2)
                ORDER BY wake_at LIMIT 1 FOR UPDATE SKIP LOCKED",
            ),
            take_over: sql(
                "SELECT e.id FROM {execution} AS e
                WHERE e.runner IS NOT NULL AND e.ended_at IS NULL
                  AND (SELECT mode FROM {format}) <> 'stopped'
                  AND e.plan = ANY ((SELECT plans FROM {runner} WHERE id = $1)::text[])
                  AND e.id <> ALL ($2)
                  AND NOT EXISTS (SELECT FROM {runner} AS r WHERE r.id = e.runner
                    AND r.seen_at > clock_timestamp() - $3 * interval '1 millisecond')
                LIMIT 1 FOR UPDATE OF e SKIP LOCKED",
            ),
            // There are few definitions, and mostly none that nobody has: then
            // this does not look at the executions at all.
            stranger: sql(
                "WITH living AS (
                  SELECT id, plans FROM {runner}
                  WHERE seen_at > clock_timestamp() - $3 * interval '1 millisecond'
                ), own AS (
                  SELECT p.workflow, max(p.offered_at) AS offered_at FROM {plan} AS p
                  WHERE p.fingerprint = ANY ((SELECT plans FROM {runner} WHERE id = $1)::text[])
                  GROUP BY p.workflow
                ), strange AS (
                  SELECT p.fingerprint, own.offered_at > p.offered_at AS is_later
                  FROM {plan} AS p JOIN own USING (workflow)
                  WHERE NOT EXISTS (SELECT FROM living WHERE p.fingerprint = ANY (living.plans))
                )
                SELECT found.id, strange.is_later FROM strange CROSS JOIN LATERAL (
                  SELECT e.id FROM {execution} AS e
                  WHERE e.plan = strange.fingerprint AND e.ended_at IS NULL AND e.id <> ALL ($2)
                    AND (SELECT mode FROM {format}) <> 'stopped'
                    AND (e.runner IS NULL AND e.wake_at <= clock_timestamp()
                      OR e.runner IS NOT NULL
                        AND NOT EXISTS (SELECT FROM living WHERE living.id = e.runner))
                    AND (strange.is_later OR greatest(e.wake_at, e.updated_at)
                      <= clock_timestamp() - $4 * interval '1 millisecond')
                  LIMIT 1 FOR UPDATE SKIP LOCKED
                ) AS found LIMIT 1",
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
            rules: Rules::default(),
            shared: Arc::new(Shared {
                sql: Sql::new(&names),
                own,
                channel: names.channel(),
                lock: names.lock(),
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
            // Two that create a table at the same time come into each other's way. And that
            // one is there already is no news for the log.
            let alone = "SELECT pg_advisory_xact_lock(hashtext('ranvier')),
                                set_config('client_min_messages', 'warning', true)";
            sqlx::query(alone).execute(&mut *tx).await?;
            sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *tx).await?;
            tx.commit().await
        };
        match in_time(Duration::from_secs(60), create).await {
            Err(error) if error.code().is_some_and(|code| code == "3F000") => {
                Err(StoreError::Prefix("there is no such schema".to_owned()))
            }
            created => {
                created?;
                Self::open(pool, prefix).await
            }
        }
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
    pub fn value_limit(mut self, bytes: usize) -> Self {
        self.rules.value_limit = bytes;
        self
    }

    /// Encrypts the values of the executions that are started from now on, and
    /// reads those that are encrypted. Every process needs the same one, see
    /// [`require_encryption`](crate::Client::require_encryption).
    #[must_use]
    pub fn codec(mut self, codec: impl Codec) -> Self {
        self.rules.codec = Some(Arc::new(codec));
        self
    }

    /// Whoever has no tenant and does not say that it means all of them, see
    /// [`across_tenants`](crate::Client::across_tenants), can neither start an
    /// execution nor find one. It is for the code that has forgotten the tenant.
    #[must_use]
    pub fn tenant_required(mut self) -> Self {
        self.rules.by_tenant = true;
        self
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

    /// Writes definitions down, unless they are there. The connections of the
    /// application may all be lent, one of them to whoever asks for this.
    async fn offer(&self, plans: &[Arc<Plan>]) -> Result<()> {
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
            .execute(&self.shared.own);
        in_time(self.limit, offer).await?;
        for (fingerprint, plan) in new {
            self.remember(fingerprint, plan.clone());
        }
        Ok(())
    }

    /// The first write of an execution, in a transaction of the application.
    /// It is `Changed` if there is one with this id.
    pub(crate) async fn append_in(
        &self,
        tx: &mut PgConnection,
        change: &Change,
    ) -> Result<Appended<Hold>> {
        if let Some(Birth { plan, .. }) = &change.birth {
            // Not with the pool of the application: whoever holds its last
            // connection may be waiting for this.
            self.offer(std::slice::from_ref(plan)).await?;
        }
        let write = self.query(&change.sealed(), None);
        let write = write.map_err(StoreError::from)?;
        let sql = &self.shared.sql;
        let write = async {
            let accept = sqlx::query_as(sql.accept.clone()).bind(self.shared.lock);
            let (level, _): (String, String) = accept.fetch_one(&mut *tx).await?;
            if level != "read committed" {
                let now = sqlx::query(sql.accept_now.clone());
                now.execute(&mut *tx).await?;
            }
            write.fetch_one(&mut *tx).await
        };
        let row = in_time(self.limit, write).await?;
        Ok(born(&row)?)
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
        // Its statement reads the mode after this one has the lock.
        let waits = if change.birth.is_some() {
            let lock = self.shared.lock;
            format!("; SELECT pg_catalog.pg_advisory_xact_lock_shared({lock})")
        } else {
            String::new()
        };
        let begin = async || {
            let begin = AssertSqlSafe(lent::begin(self.limit) + &waits);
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
            None if change.birth.is_some() || !change.beside.is_empty() => begin().await?,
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
                match self
                    .write_beside(&mut hold.tx, change.write, beside)
                    .await?
                {
                    Some(written) => told.extend(written),
                    None => return Ok(Err(Appended::Changed(None))),
                }
            }
            let row = query.fetch_optional(&mut *hold.tx).await?;
            Ok::<_, Error>(match row {
                Some(row) if change.birth.is_some() => match born(&row)? {
                    Appended::Written => Ok(told),
                    other => Err(other),
                },
                Some(row) => {
                    told.extend(woken(change, &row)?);
                    Ok(told)
                }
                None => Err(Appended::Changed(None)),
            })
        };
        let written = written.await;
        match written {
            Ok(Ok(told)) => {
                hold.tx.commit().await?;
                return Ok((Appended::Written, told));
            }
            // The children go with the parent that did not begin.
            Ok(Err(other)) if change.birth.is_some() => {
                hold.tx.rollback().await?;
                return Ok((other, Vec::new()));
            }
            _ => {}
        }
        // It did nothing, or it failed: that can be because of what the step did
        // to its transaction.
        if let Some(loan) = loan
            && !loan.is_open(&self.shared.own).await?
        {
            return Ok((Appended::Escaped, Vec::new()));
        }
        _ = written?;
        if is_apart {
            let back = sqlx::raw_sql("ROLLBACK TO SAVEPOINT beside");
            back.execute(&mut *hold.tx).await?;
        }
        Ok((Appended::Changed(Some(hold)), Vec::new()))
    }

    /// The other execution and its new revision, if it has one. Nothing at all
    /// if the whole write is not to happen.
    async fn write_beside(
        &self,
        tx: &mut PgConnection,
        write: Uuid,
        beside: &Beside,
    ) -> Result<Option<Option<(String, u64)>>, Error> {
        let sql = &self.shared.sql;
        match beside {
            Beside::Start(child) => {
                let row = self.query(child, None)?.fetch_one(tx).await?;
                if !matches!(born(&row)?, Appended::Written) {
                    return Err(Error::Corrupt("a child is there already".to_owned()));
                }
                Ok(Some(Some((child.id.clone(), child.expect + 1))))
            }
            Beside::Note(note) => {
                let written = self.query(note, None)?.fetch_optional(tx).await?;
                Ok(written.map(|_| Some((note.id.clone(), note.expect + 1))))
            }
            Beside::Told { id, number } => {
                let told = sqlx::query(sql.told.clone())
                    .bind(id)
                    .bind(i64::try_from(*number).unwrap_or(i64::MAX));
                let told = told.execute(tx).await?;
                Ok((told.rows_affected() > 0).then_some(None))
            }
            Beside::Advance(advance) => {
                let set = self.advance(advance)?.execute(tx).await?;
                Ok((set.rows_affected() > 0).then_some(None))
            }
            Beside::Cancel { id, by } => {
                // First the lock: what is written while this waits for it is not
                // seen by the same statement.
                let lock = sqlx::query_scalar::<_, i64>(sql.lock.clone()).bind(id);
                let Some(revision) = lock.fetch_optional(&mut *tx).await? else {
                    return Ok(Some(None));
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
                let revision = u64::try_from(revision).unwrap_or(0) + 1;
                Ok(Some(Some((id.clone(), revision))))
            }
        }
    }

    fn advance(&self, advance: &Advance) -> Result<Query<'static, Postgres, PgArguments>, Error> {
        let sql = &self.shared.sql;
        let text = match &advance.before {
            None => &sql.new_schedule,
            Some(_) => &sql.advance,
        };
        let query = sqlx::query(text.clone())
            .bind(&advance.name)
            .bind(&advance.workflow)
            .bind(serde_json::to_string(&advance.rule)?)
            .bind(&advance.fingerprint)
            .bind(advance.next.0)
            .bind(&advance.last);
        Ok(match &advance.before {
            None => query,
            Some((fingerprint, next)) => query
                .bind(i64::from(advance.skips))
                .bind(fingerprint)
                .bind(next.map(|next| next.0)),
        })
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
            (Some(birth), Some(Record::Started(started))) => query
                .bind(&birth.plan.name)
                .bind(positions)
                .bind(serde_json::to_string(&started.caller)?)
                .bind(started.caller.tenant.as_deref().map(column))
                .bind(&started.parent)
                .bind(birth.belongs)
                // A step that waits for it has an execution that is not encrypted.
                .bind(started.sealed_by.is_some() || started.parent.is_some()),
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
                    .bind(i64::from(change.troubles))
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
            Call::Troubled => Some(format!("{revision} trouble {id}")),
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

    async fn find_stranger(
        &self,
        runner: Uuid,
        (dead_after, ignored_for): (Duration, Duration),
        except: &[String],
    ) -> Result<Option<Stranger<Hold>>, Error> {
        let milliseconds = |time: Duration| i64::try_from(time.as_millis()).unwrap_or(i64::MAX);
        let begin = AssertSqlSafe(lent::begin(self.limit));
        let mut tx = self.pool.begin_with(begin).await?;
        let found = sqlx::query_as::<_, (String, bool)>(self.shared.sql.stranger.clone())
            .bind(runner)
            .bind(except)
            .bind(milliseconds(dead_after))
            .bind(milliseconds(ignored_for));
        let Some((id, is_later)) = found.fetch_optional(&mut *tx).await? else {
            tx.rollback().await?;
            return Ok(None);
        };
        let mut hold = Hold { tx, loan: None };
        let loaded = self.look(Some(&mut hold), &id).await?;
        Ok(loaded.map(|loaded| Stranger {
            loaded,
            hold,
            is_later,
        }))
    }

    /// Lets everybody look again: something has changed that is no execution.
    async fn tell_all(&self) {
        _ = self.shared.changes.send(Changed::Anything);
        let call = sqlx::query("SELECT pg_catalog.pg_notify($1, 'mode')");
        let call = call.bind(&self.shared.channel).execute(&self.pool);
        if !matches!(tokio::time::timeout(LONGEST_CALL, call).await, Ok(Ok(_))) {
            tracing::debug!("other processes were not told of a setting");
        }
    }

    /// Changes what holds for all who start something. Starts wait for this one
    /// as long as it waits for them. False if one of them did not end in time.
    async fn set(&self, set: Query<'static, Postgres, PgArguments>) -> Result<bool> {
        let (limit, lock) = (self.limit.as_millis() * 4 / 5, self.shared.lock);
        let begin = format!(
            "{}; SET LOCAL lock_timeout = {}; SELECT pg_catalog.pg_advisory_xact_lock({lock})",
            lent::begin(self.limit),
            limit.clamp(1, i32::MAX as u128)
        );
        let set = async {
            let mut tx = self.pool.begin_with(AssertSqlSafe(begin)).await?;
            set.execute(&mut *tx).await?;
            tx.commit().await?;
            Ok::<_, Error>(())
        };
        match in_time(self.limit.saturating_mul(2), set).await {
            Ok(()) => {
                self.tell_all().await;
                Ok(true)
            }
            Err(error) if error.code().is_some_and(|code| code == "55P03") => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}

/// How many executions one statement deletes, with all that belongs to them.
const PURGED_AT_ONCE: i64 = 100;

/// What became of the first write of an execution.
fn born(row: &PgRow) -> Result<Appended<Hold>, Error> {
    Ok(match (row.try_get(0)?, row.try_get(1)?, row.try_get(2)?) {
        (false, _, _) => Appended::NotAccepting,
        (true, false, _) => Appended::NotSealed,
        (true, true, false) => Appended::Changed(None),
        (true, true, true) => Appended::Written,
    })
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
    let record = |(kind, body): (String, String)| {
        let record = json(&body).and_then(|body| Ok(Record::from_row(&Written { kind, body })?));
        match record {
            // Whoever claims it sets it aside; an error here would come before
            // every other execution, again and again.
            Err(Error::Corrupt(why)) => Ok(Record::Unread(why)),
            record => record,
        }
    };
    let records = kinds.into_iter().zip(bodies).map(record);
    Ok(Loaded {
        id: id.to_owned(),
        revision: u64::try_from(row.try_get::<i64, _>(0)?).unwrap_or(0),
        workflow: row.try_get(1)?,
        head: Head {
            phase: unword(row.try_get(2)?)?,
            step: row.try_get(3)?,
            reason: row.try_get(4)?,
            stands: row.try_get(5)?,
            wake_at: row.try_get::<Option<i64>, _>(6)?.map(Time),
            owner: row.try_get(7)?,
            plan: row.try_get(8)?,
            positions: json(row.try_get(9)?)?,
        },
        records: records.collect::<Result<_, Error>>()?,
        seal: None,
        times: (
            Time(row.try_get(12)?),
            Time(row.try_get(13)?),
            row.try_get::<Option<i64>, _>(14)?.map(Time),
        ),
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

fn unword<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    let value: Result<_, Unknown> = T::deserialize(text.into_deserializer());
    value.map_err(|_| Error::Corrupt(format!("the word {text:?}")))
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
            _ => None,
        });
        let births = births.chain(change.birth.clone());
        let plans: Vec<_> = births.map(|birth| birth.plan).collect();
        self.offer(&plans).await?;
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

    async fn ends(&self, hold: Option<&mut Hold>, ids: &[String]) -> Result<Vec<Ended>> {
        let query = sqlx::query_as(self.shared.sql.ends.clone()).bind(ids);
        let find = async {
            match hold {
                Some(hold) => query.fetch_all(&mut *hold.tx).await,
                None => query.fetch_all(&self.pool).await,
            }
        };
        let rows: Vec<(String, String, i64, String)> = in_time(self.limit, find).await?;
        let end = |(id, body, number, key): (String, String, i64, String)| {
            Ok(Ended {
                id,
                key,
                number: u64::try_from(number).unwrap_or(0),
                record: Record::Ended(json(&body)?),
            })
        };
        rows.into_iter().map(end).collect()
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

    async fn register(
        &self,
        runner: Uuid,
        name: &str,
        plans: &[Arc<Plan>],
        schedules: &[String],
    ) -> Result<()> {
        self.offer(plans).await?;
        let (sql, own) = (&self.shared.sql, &self.shared.own);
        let fingerprints: Vec<_> = plans.iter().map(|plan| plan.fingerprint()).collect();
        let register = async {
            sqlx::query(sql.clear.clone()).execute(own).await?;
            sqlx::query(sql.register.clone())
                .bind(runner)
                .bind(name)
                .bind(fingerprints)
                .bind(schedules)
                .execute(own)
                .await
        };
        in_time(self.limit, register).await?;
        Ok(())
    }

    async fn runners(&self, dead_after: Duration) -> Result<Vec<Sign>> {
        let query = sqlx::query_as(self.shared.sql.runners.clone());
        let query = query.bind(dead_after.as_millis() as f64);
        let rows: Vec<(String, i64, Vec<String>)> =
            in_time(self.limit, query.fetch_all(&self.pool)).await?;
        let sign = |(name, seen_at, plans)| Sign {
            name,
            seen_at,
            plans,
        };
        Ok(rows.into_iter().map(sign).collect())
    }

    async fn beat(&self, runner: Uuid) -> Result<Option<Beat>> {
        let query = sqlx::query_as(self.shared.sql.beat.clone()).bind(runner);
        let seen: Option<(i64, Vec<String>, Vec<i64>, String)> =
            in_time(self.limit, query.fetch_optional(&self.shared.own)).await?;
        let Some((now, ids, revisions, mode)) = seen else {
            return Ok(None);
        };
        let revisions = revisions.into_iter();
        let revisions = revisions.map(|it| u64::try_from(it).unwrap_or(0));
        Ok(Some(Beat {
            now: Time(now),
            owned: ids.into_iter().zip(revisions).collect(),
            mode: unword(&mode)?,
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

    async fn claim_stranger(
        &self,
        runner: Uuid,
        dead_after: Duration,
        ignored_for: Duration,
        except: &[String],
    ) -> Result<Option<Stranger<Hold>>> {
        let find = self.find_stranger(runner, (dead_after, ignored_for), except);
        Ok(in_time(self.limit, find).await?)
    }

    async fn prefer(&self, plan: &Arc<Plan>) -> Result<()> {
        let prefer = sqlx::query(self.shared.sql.prefer.clone())
            .bind(plan.fingerprint())
            .bind(&plan.name)
            .bind(&plan.version)
            .bind(serde_json::to_string(&**plan).map_err(Error::from)?);
        in_time(self.limit, prefer.execute(&self.pool)).await?;
        Ok(())
    }

    async fn is_later(&self, fingerprint: &str, than: &str) -> Result<bool> {
        let query = sqlx::query_scalar(self.shared.sql.is_later.clone());
        let query = query.bind(fingerprint).bind(than);
        Ok(in_time(self.limit, query.fetch_one(&self.pool)).await?)
    }

    async fn list(&self, filter: &Filter, tenant: Option<&str>) -> Result<Vec<Summary>> {
        let quiet = filter
            .unchanged_for
            .map(|quiet| quiet.as_millis().min(1 << 47) as i64);
        let query = sqlx::query_scalar(self.shared.sql.list.clone())
            .bind(&filter.after)
            .bind(filter.unfinished)
            .bind(&filter.workflow)
            .bind(filter.state.map(Phase::word))
            .bind(&filter.tenant)
            .bind(tenant)
            .bind(&filter.parent)
            .bind(quiet)
            .bind(filter.limit as i64)
            // Planned for what is asked for, so that it can use the indexes.
            .persistent(false);
        let rows: Vec<String> = in_time(self.limit, query.fetch_all(&self.pool)).await?;
        Ok(rows
            .iter()
            .map(|row| json(row))
            .collect::<Result<_, Error>>()?)
    }

    async fn times(&self, id: &str) -> Result<Vec<i64>> {
        let query = sqlx::query_scalar(self.shared.sql.times.clone()).bind(id);
        Ok(in_time(self.limit, query.fetch_all(&self.pool)).await?)
    }

    async fn mode(&self) -> Result<Setting> {
        type Row = (String, Option<String>, Option<String>, Option<i64>, bool);
        let query = sqlx::query_as(self.shared.sql.mode.clone());
        let row: Row = in_time(self.limit, query.fetch_one(&self.pool)).await?;
        let (mode, by, reason, at, requires_encryption) = row;
        Ok(Setting {
            mode: unword(&mode)?,
            by: by.map(|by| json(&by)).transpose()?,
            reason,
            at,
            requires_encryption,
        })
    }

    async fn set_mode(&self, mode: Mode, by: &Actor, reason: &str) -> Result<bool> {
        let by = serde_json::to_string(by).map_err(Error::from)?;
        let set = sqlx::query(self.shared.sql.set_mode.clone());
        let set = set.bind(word(&mode)?).bind(by).bind(column(reason));
        self.set(set).await
    }

    async fn require_encryption(&self) -> Result<bool> {
        self.set(sqlx::query(self.shared.sql.require_encryption.clone()))
            .await
    }

    async fn troubled(&self, workflow: &str, after: &str) -> Result<Vec<Troubled>> {
        let query = sqlx::query_as(self.shared.sql.troubled.clone());
        let query = query.bind(workflow).bind(after).bind(PAGE as i64);
        let rows: Vec<(String, i64)> = in_time(self.limit, query.fetch_all(&self.pool)).await?;
        let of = |(id, number)| Troubled {
            id,
            number: u64::try_from(number).unwrap_or(0),
        };
        Ok(rows.into_iter().map(of).collect())
    }

    async fn purge(
        &self,
        workflow: &str,
        older_than: Duration,
        tenant: Option<&str>,
        after: &str,
    ) -> Result<Option<(String, u64)>> {
        let query = sqlx::query_as(self.shared.sql.purge.clone())
            .bind(after)
            .bind(workflow)
            .bind(i64::try_from(older_than.as_millis()).unwrap_or(i64::MAX) as f64)
            .bind(tenant.map(column))
            .bind(PURGED_AT_ONCE);
        let (last, gone): (Option<String>, i64) =
            in_time(self.limit, query.fetch_one(&self.pool)).await?;
        Ok(last.map(|last| (last, u64::try_from(gone).unwrap_or(0))))
    }

    async fn schedules(&self, dead_after: Duration) -> Result<Vec<Entry>> {
        let query = sqlx::query(self.shared.sql.schedules.clone());
        let query = query.bind(dead_after.as_millis() as f64);
        let rows = in_time(self.limit, query.fetch_all(&self.pool)).await?;
        let entry = |row: &PgRow| -> Result<Entry, Error> {
            let by: Option<String> = row.try_get(6)?;
            let skipped: i64 = row.try_get(9)?;
            Ok(Entry {
                name: row.try_get(0)?,
                workflow: row.try_get(1)?,
                rule: json(row.try_get(2)?)?,
                fingerprint: row.try_get(3)?,
                next: row.try_get::<Option<i64>, _>(4)?.map(Time),
                held: row.try_get(5)?,
                by: by.map(|by| json(&by)).transpose()?,
                reason: row.try_get(7)?,
                last: row.try_get(8)?,
                skipped: u64::try_from(skipped).unwrap_or(0),
                has_runner: row.try_get(10)?,
                is_running: row.try_get(11)?,
            })
        };
        Ok(rows.iter().map(entry).collect::<Result<_, _>>()?)
    }

    async fn set_schedule(&self, advance: &Advance) -> Result<bool> {
        let set = self.advance(advance).map_err(StoreError::from)?;
        let set = in_time(self.limit, set.execute(&self.pool)).await?;
        Ok(set.rows_affected() > 0)
    }

    async fn hold_schedule(&self, name: &str, by: &Actor, reason: Option<&str>) -> Result<bool> {
        let hold = sqlx::query(self.shared.sql.hold.clone())
            .bind(name)
            .bind(serde_json::to_string(by).map_err(Error::from)?)
            .bind(reason.map(column));
        let held = in_time(self.limit, hold.execute(&self.pool)).await?;
        self.tell_all().await;
        Ok(held.rows_affected() > 0)
    }

    async fn delete_schedule(&self, name: &str, dead_after: Duration) -> Result<bool> {
        let delete = sqlx::query(self.shared.sql.delete.clone())
            .bind(name)
            .bind(dead_after.as_millis() as f64);
        let deleted = in_time(self.limit, delete.execute(&self.pool)).await?;
        Ok(deleted.rows_affected() > 0)
    }

    fn rules(&self) -> &Rules {
        &self.rules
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
}

fn heard_of(call: &str) -> Option<Changed> {
    let mut words = call.splitn(3, ' ');
    Some(Changed::One {
        revision: words.next()?.parse().ok()?,
        calls: match words.next()? {
            "waiters" => Call::Waiters,
            "trouble" => Call::Troubled,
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
                let changed = heard_of(heard.payload());
                _ = changes.send(changed.unwrap_or(Changed::Anything));
            }
        };
        let heard: std::result::Result<(), sqlx::Error> = heard.await;
        if let Err(error) = heard {
            tracing::warn!(%error, "does not hear of changes, and looks from time to time");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
