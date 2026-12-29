//! Who did what, in the PostgreSQL of the application, and proof that nobody has changed it
//! since.
//!
//! ```no_run
//! use ranvier::Caller;
//! use ranvier_audit::{Entry, Keys, Log};
//!
//! # async fn grant(pool: sqlx::PgPool, key: [u8; 32]) -> Result<(), Box<dyn std::error::Error>> {
//! let log = Log::create(pool.clone(), "shop", Keys::new("2027", key)).await?;
//! tokio::spawn(log.clone().run(ranvier::http::terminated()));
//!
//! // It is there if what it is about is, and only then.
//! let mut tx = pool.begin().await?;
//! sqlx::query("UPDATE shop_user SET role = 'operator' WHERE id = 'lee'")
//!     .execute(&mut *tx)
//!     .await?;
//! let entry = Entry::new(&Caller::new("kim"), "user.role.grant").on("user/lee");
//! log.record(&mut tx, entry).await?;
//! tx.commit().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # What it proves
//!
//! Every ten seconds [`Log::run`] seals the new entries. From then on [`Log::check`] finds
//! an entry that was changed, added to a seal or deleted, and a seal that is missing before
//! others.
//!
//! - It does not find what was changed **before** it was sealed.
//! - Whoever can delete in the database can delete the last seals and their entries, and
//!   whoever has a key as well can make everything anew. An [`Anchor`] keeps the seals where
//!   they cannot get at them, and `check` compares.
//! - It does not say whether an entry was true when it was written.

mod entry;
#[cfg(feature = "inspector")]
mod inspector;
mod names;
mod seal;
#[cfg(test)]
mod tests;

pub use entry::{Entry, Recorded};
pub use seal::{Broken, Keys, Seal};

use entry::COLUMNS;
use names::Names;
use serde::Serialize;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection, PgPool, Row, SqlSafeStr, SqlStr};
use std::error::Error;
use std::fmt;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

/// How many entries one seal has at most.
const MOST: i64 = 10_000;
/// How many seals are read at once.
const PAGE: i64 = 100;
/// How often [`Log::run`] looks for new entries, if nobody says otherwise.
const EVERY: Duration = Duration::from_secs(10);

type BoxError = Box<dyn Error + Send + Sync>;
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What did not work.
#[derive(Debug)]
#[non_exhaustive]
pub enum AuditError {
    /// The prefix is not a name of small letters, digits and `_`, with or without a schema
    /// before it, or it is too long.
    Prefix,
    /// There are no tables with this prefix, or they are of another version.
    NoTables,
    /// The database did not do what it was asked.
    Database(sqlx::Error),
    /// These entries are not as they were, and are left where they are.
    Broken(Broken),
    /// A file or a seal could not be kept.
    Kept(BoxError),
}

impl fmt::Display for AuditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prefix => f.write_str("the prefix is not a plain name, or too long"),
            Self::NoTables => f.write_str("there are no tables of this version with this prefix"),
            Self::Database(error) => write!(f, "the database: {error}"),
            Self::Broken(broken) => broken.fmt(f),
            Self::Kept(error) => write!(f, "it could not be kept: {error}"),
        }
    }
}

impl Error for AuditError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            Self::Broken(broken) => Some(broken),
            Self::Kept(error) => Some(&**error),
            _ => None,
        }
    }
}

impl From<sqlx::Error> for AuditError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

type Result<T, E = AuditError> = std::result::Result<T, E>;

/// Keeps seals where nobody who can change the database can change them: a bucket whose
/// objects cannot be deleted, the log of another company, a mailbox.
pub trait Anchor: Send + Sync + 'static {
    /// Keeps this one. It is asked again until it says that it has, and can be asked twice.
    fn keep(&self, seal: &Seal) -> impl Future<Output = Result<(), BoxError>> + Send;
}

trait AnyAnchor: Send + Sync {
    fn keep<'a>(&'a self, seal: &'a Seal) -> BoxFuture<'a, Result<(), BoxError>>;
}

impl<A: Anchor> AnyAnchor for A {
    fn keep<'a>(&'a self, seal: &'a Seal) -> BoxFuture<'a, Result<(), BoxError>> {
        Box::pin(Anchor::keep(self, seal))
    }
}

/// Where entries are written, sealed and found. It is cheap to clone.
#[derive(Clone)]
pub struct Log {
    pool: PgPool,
    names: Names,
    keys: Keys,
    sql: Arc<Sql>,
    every: Duration,
    anchor: Option<Arc<dyn AnyAnchor>>,
}

impl fmt::Debug for Log {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Log").field(&self.names).finish()
    }
}

struct Sql {
    record: SqlStr,
    lock: SqlStr,
    last: SqlStr,
    open: SqlStr,
    mark: SqlStr,
    seal: SqlStr,
    seals: SqlStr,
    of_seal: SqlStr,
    is_open: SqlStr,
    not_anchored: SqlStr,
    anchored: SqlStr,
    delete: SqlStr,
    archived: SqlStr,
    search: SqlStr,
}

const SEAL: &str = "number, at, first_at, last_at, count, digest, previous, key, mac";

impl Sql {
    fn new(names: &Names) -> Self {
        let sql = |text: &str| {
            let text = text
                .replace("{columns}", COLUMNS)
                .replace("{of_seal}", SEAL);
            AssertSqlSafe(names.fill(&text)).into_sql_str()
        };
        Self {
            record: sql("INSERT INTO {audit}
                (what, target, subject, via, tenant, reason, outcome, request, detail, agent)
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"),
            // One at a time makes seals, and nobody else waits for it.
            lock: sql("LOCK TABLE {seal} IN SHARE ROW EXCLUSIVE MODE"),
            last: sql("SELECT {of_seal} FROM {seal} ORDER BY number DESC LIMIT 1"),
            open: sql(
                "SELECT {columns}, (extract(epoch FROM clock_timestamp()) * 1000000)::int8
                FROM {audit} WHERE seal IS NULL ORDER BY id LIMIT $1 FOR UPDATE",
            ),
            mark: sql("UPDATE {audit} AS entry SET seal = $1, place = new.place
                FROM unnest($2::int8[]) WITH ORDINALITY AS new (id, place)
                WHERE entry.id = new.id"),
            seal: sql("INSERT INTO {seal} ({of_seal}) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"),
            seals: sql("SELECT {of_seal}, archived_mac FROM {seal}
                WHERE number > $1 ORDER BY number LIMIT $2"),
            of_seal: sql("SELECT {columns} FROM {audit} WHERE seal = $1 ORDER BY place"),
            is_open: sql(
                "SELECT count(*), (extract(epoch FROM min(at)) * 1000000)::int8,
                (SELECT count(*) FROM {audit} AS lost WHERE seal IS NOT NULL
                  AND NOT EXISTS (SELECT FROM {seal} WHERE number = lost.seal))
                FROM {audit} WHERE seal IS NULL",
            ),
            not_anchored: sql("SELECT {of_seal} FROM {seal} WHERE anchored_at IS NULL
                ORDER BY number LIMIT $1"),
            anchored: sql("UPDATE {seal} SET anchored_at = clock_timestamp() WHERE number = $1"),
            delete: sql("DELETE FROM {audit} WHERE seal = $1"),
            archived: sql(
                "UPDATE {seal} SET archived_at = clock_timestamp(), archived_mac = $2
                WHERE number = $1",
            ),
            search: sql("SELECT {columns} FROM {audit}
                WHERE ($1::int8 IS NULL OR id < $1) AND ($2::text IS NULL OR target = $2)
                  AND ($3::text IS NULL OR subject = $3) AND ($4::text IS NULL OR tenant = $4)
                  AND ($5::text IS NULL OR what = $5) AND ($6::text IS NULL OR request = $6)
                ORDER BY id DESC LIMIT $7"),
        }
    }
}

impl Seal {
    fn read(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            number: row.try_get(0)?,
            at: row.try_get(1)?,
            first_at: row.try_get(2)?,
            last_at: row.try_get(3)?,
            count: row.try_get(4)?,
            digest: row.try_get(5)?,
            previous: row.try_get(6)?,
            key: row.try_get(7)?,
            mac: row.try_get(8)?,
        })
    }
}

/// Which entries to [`search`](Log::search). Without anything, that is the last ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Search {
    /// Those about this.
    pub target: Option<String>,
    /// Those of this person or program.
    pub subject: Option<String>,
    /// Those of this tenant.
    pub tenant: Option<String>,
    /// Those that are this.
    pub what: Option<String>,
    /// Those of this request.
    pub request: Option<String>,
    /// Those with a smaller number than this: the last one of the page before.
    pub before: Option<i64>,
    /// At most so many, from 1 to 500. 0 is 50.
    pub limit: u32,
}

/// What [`Log::check`] has found.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Checked {
    /// How many seals there are.
    pub seals: i64,
    /// How many entries they have that are in the database, and are as they were.
    pub entries: i64,
    /// Up to this seal the entries are in files. [`Keys::check_file`] checks those.
    pub archived_to: Option<i64>,
    /// How many entries are not sealed yet.
    pub open: i64,
    /// When the oldest of those was written, in microseconds since 1970. If that is long
    /// ago, nothing seals.
    pub open_since: Option<i64>,
    /// What is not as it was. Nothing if all is well.
    pub broken: Vec<Broken>,
}

/// The entries of one seal, as [`Log::archive`] gives them away.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct File {
    /// Such as `shop-audit-000000000007.jsonl`. It is the same if it is given away again.
    pub name: String,
    /// The seal, which is the first line of the content.
    pub seal: Seal,
    /// A JSON a line.
    pub content: Vec<u8>,
}

impl Log {
    /// Opens the tables whose names begin with this prefix: `shop` for `shop_audit` and
    /// `shop_audit_seal`, or `ops.shop` for those in the schema `ops`.
    ///
    /// # Errors
    ///
    /// [`AuditError::NoTables`] if they are not there.
    pub async fn open(pool: PgPool, prefix: &str, keys: Keys) -> Result<Self> {
        let names = Names::read(prefix)?;
        let sql = Sql::new(&names);
        let mut on = pool.acquire().await?;
        // What the connection knows of tables may be from before they were changed.
        on.clear_cached_statements().await?;
        // Every column of both tables.
        for look in [&sql.seals, &sql.not_anchored, &sql.of_seal, &sql.search] {
            // It is only prepared.
            (&mut *on).prepare(look.clone()).await.map_err(|error| {
                let code = error.as_database_error().and_then(|error| error.code());
                match code.as_deref() {
                    // No table, no schema, no column.
                    Some("42P01" | "3F000" | "42703") => AuditError::NoTables,
                    _ => error.into(),
                }
            })?;
        }
        drop(on);
        Ok(Self {
            pool,
            names,
            keys,
            sql: Arc::new(sql),
            every: EVERY,
            anchor: None,
        })
    }

    /// Creates the tables if there are none, and opens them.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub async fn create(pool: PgPool, prefix: &str, keys: Keys) -> Result<Self> {
        let mut tx = pool.begin().await?;
        // Two that create a table at the same time come into each other's way. And that one is
        // there already is no news for the log.
        let alone = "SELECT pg_advisory_xact_lock(hashtext('ranvier')),
                            set_config('client_min_messages', 'warning', true)";
        sqlx::query(alone).execute(&mut *tx).await?;
        let sql = Self::schema_sql(prefix)?;
        sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut *tx).await?;
        tx.commit().await?;
        Self::open(pool, prefix, keys).await
    }

    /// The SQL that creates the tables, for the migrations of an application.
    ///
    /// # Errors
    ///
    /// If the prefix is not a name.
    pub fn schema_sql(prefix: &str) -> Result<String> {
        Ok(Names::read(prefix)?.fill(include_str!("schema.sql")))
    }

    /// How often [`run`](Self::run) seals. Until then nobody finds what was changed.
    #[must_use]
    pub fn every(self, every: Duration) -> Self {
        Self { every, ..self }
    }

    /// Also keeps the seals elsewhere.
    #[must_use]
    pub fn anchor(self, anchor: impl Anchor) -> Self {
        Self {
            anchor: Some(Arc::new(anchor)),
            ..self
        }
    }

    /// Writes an entry in a transaction of the application or of a step: it is there if that
    /// is committed, and only then. No such transaction waits for another because of it.
    ///
    /// # Errors
    ///
    /// If it is not written. The transaction can do nothing more then.
    pub async fn record(&self, tx: &mut PgConnection, entry: Entry) -> Result<()> {
        let (texts, agent) = entry.into_parts();
        let mut query = sqlx::query(self.sql.record.clone());
        for text in texts {
            query = query.bind(text);
        }
        query.bind(agent).execute(tx).await?;
        Ok(())
    }

    /// Writes an entry about something that has no transaction, such as a refusal.
    ///
    /// # Errors
    ///
    /// If it is not written.
    pub async fn write(&self, entry: Entry) -> Result<()> {
        let mut connection = self.pool.acquire().await?;
        self.record(&mut connection, entry).await
    }

    /// Seals the new entries every ten seconds, or as [`every`](Self::every) says, until
    /// `stop` is ready, and then once more. Several processes can do so.
    ///
    /// What does not work is written to the log and tried again.
    pub async fn run(self, stop: impl Future<Output = ()> + Send) {
        let mut stop = pin!(stop);
        let mut is_last = false;
        loop {
            if let Err(error) = self.seal_all().await {
                tracing::error!(%error, "the audit log cannot be sealed");
            }
            if is_last {
                return;
            }
            tokio::select! {
                () = &mut stop => is_last = true,
                () = tokio::time::sleep(self.every) => {}
            }
        }
    }

    /// Seals what is not sealed yet, and [anchors](Self::anchor) it. Gives how many seals it
    /// has made.
    ///
    /// # Errors
    ///
    /// If something is left.
    pub async fn seal_all(&self) -> Result<u32> {
        let mut made = 0;
        while let Some(count) = self.seal_some().await? {
            made += 1;
            if i64::from(count) < MOST {
                break;
            }
        }
        if let Some(anchor) = &self.anchor {
            loop {
                let seals = sqlx::query(self.sql.not_anchored.clone()).bind(PAGE);
                let seals = seals.fetch_all(&self.pool).await?;
                for seal in &seals {
                    let seal = Seal::read(seal)?;
                    anchor.keep(&seal).await.map_err(AuditError::Kept)?;
                    let anchored = sqlx::query(self.sql.anchored.clone()).bind(seal.number);
                    anchored.execute(&self.pool).await?;
                }
                if seals.is_empty() {
                    break;
                }
            }
        }
        Ok(made)
    }

    /// How many entries were there to be sealed.
    async fn seal_some(&self) -> Result<Option<i32>> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(self.sql.lock.clone()).execute(&mut *tx).await?;
        let open = sqlx::query(self.sql.open.clone()).bind(MOST);
        let rows = open.fetch_all(&mut *tx).await?;
        let Some(at) = rows.last().map(|row| row.try_get(13)).transpose()? else {
            return Ok(None);
        };
        let entries = rows.iter().map(Recorded::read);
        let entries = entries.collect::<Result<Vec<_>, _>>()?;
        let last = sqlx::query(self.sql.last.clone());
        let last = last.fetch_optional(&mut *tx).await?;
        let last = last.as_ref().map(Seal::read).transpose()?;
        let seal = self.keys.seal(last.as_ref(), at, &entries);
        let ids: Vec<_> = entries.iter().map(|entry| entry.id).collect();
        let mark = sqlx::query(self.sql.mark.clone()).bind(seal.number);
        mark.bind(ids).execute(&mut *tx).await?;
        sqlx::query(self.sql.seal.clone())
            .bind(seal.number)
            .bind(seal.at)
            .bind(seal.first_at)
            .bind(seal.last_at)
            .bind(seal.count)
            .bind(seal.digest)
            .bind(seal.previous)
            .bind(seal.key)
            .bind(seal.mac)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(seal.count))
    }

    async fn of_seal(&self, on: &mut PgConnection, number: i64) -> Result<Vec<Recorded>> {
        let rows = sqlx::query(self.sql.of_seal.clone()).bind(number);
        let rows = rows.fetch_all(on).await?;
        Ok(rows.iter().map(Recorded::read).collect::<Result<_, _>>()?)
    }

    async fn seals_after(
        &self,
        on: &mut PgConnection,
        number: i64,
    ) -> Result<Vec<(Seal, Option<String>)>> {
        let rows = sqlx::query(self.sql.seals.clone()).bind(number).bind(PAGE);
        let rows = rows.fetch_all(on).await?;
        let seals = rows
            .iter()
            .map(|row| Ok((Seal::read(row)?, row.try_get(9)?)));
        Ok(seals.collect::<Result<_, sqlx::Error>>()?)
    }

    /// Reads everything, and says what is not as it was when it was sealed. `anchored` are
    /// seals that an [`Anchor`] has kept, or none.
    ///
    /// # Errors
    ///
    /// If the database cannot be read. What is found is no error.
    pub async fn check(&self, anchored: &[Seal]) -> Result<Checked> {
        let mut found = Checked::default();
        let mut last: Option<Seal> = None;
        let mut left: Vec<_> = anchored.iter().collect();
        // As it is now, whatever is sealed and archived meanwhile.
        let now = "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY";
        let mut tx = self.pool.begin_with(now).await?;
        loop {
            let after = last.as_ref().map_or(0, |seal| seal.number);
            let seals = self.seals_after(&mut tx, after).await?;
            if seals.is_empty() {
                break;
            }
            for (seal, archived) in seals {
                let mut wrong = Vec::new();
                let (number, code) = match &last {
                    Some(last) => (last.number + 1, last.mac.as_str()),
                    None => (1, ""),
                };
                if seal.number != number {
                    wrong.push("the one before is missing");
                } else if seal.previous != code {
                    wrong.push("it does not follow the one before");
                }
                wrong.extend(self.keys.check(&seal).err());
                let mut known = left.extract_if(.., |known| known.number == seal.number);
                if known.any(|known| *known != seal) {
                    wrong.push("it is not the one that was kept elsewhere");
                }
                drop(known);
                let entries = self.of_seal(&mut tx, seal.number).await?;
                match archived {
                    None => match seal.fits(&entries) {
                        Ok(()) => found.entries += i64::from(seal.count),
                        Err(why) => wrong.push(why),
                    },
                    Some(said) if !self.keys.is_archived(&seal, &said) => {
                        wrong.push("somebody without the key says that its entries are in a file");
                    }
                    Some(_) if !entries.is_empty() => {
                        wrong.push("its entries are said to be in a file, and some are here");
                    }
                    Some(_) => found.archived_to = Some(seal.number),
                }
                found.broken.extend(wrong.into_iter().map(|why| Broken {
                    seal: Some(seal.number),
                    why: why.to_owned(),
                }));
                found.seals += 1;
                last = Some(seal);
            }
        }
        found.broken.extend(left.into_iter().map(|seal| Broken {
            seal: Some(seal.number),
            why: "it was kept elsewhere, and is missing here".to_owned(),
        }));
        let open = sqlx::query(self.sql.is_open.clone());
        let open = open.fetch_one(&mut *tx).await?;
        found.open = open.try_get(0)?;
        found.open_since = open.try_get(1)?;
        let lost: i64 = open.try_get(2)?;
        if lost > 0 {
            found.broken.push(Broken {
                seal: None,
                why: format!("{lost} entries are under a seal that is not there"),
            });
        }
        Ok(found)
    }

    /// Finds entries, the last one first.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub async fn search(&self, search: &Search) -> Result<Vec<Recorded>> {
        let limit = match search.limit {
            0 => 50,
            limit => limit.min(500),
        };
        let rows = sqlx::query(self.sql.search.clone())
            .bind(search.before)
            .bind(&search.target)
            .bind(&search.subject)
            .bind(&search.tenant)
            .bind(&search.what)
            .bind(&search.request)
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows.iter().map(Recorded::read).collect::<Result<_, _>>()?)
    }

    /// Gives the entries that are older than `age` to `keep`, a seal at a time, and deletes
    /// each one after `keep` has said that the file is safe. Their seals stay. Gives how many
    /// files that were.
    ///
    /// # Errors
    ///
    /// If `keep` did not, the database, or [`AuditError::Broken`] if the entries are not as
    /// they were. Those before are done.
    pub async fn archive<K, F>(&self, age: Duration, keep: K) -> Result<u32>
    where
        K: Fn(File) -> F + Send + Sync,
        F: Future<Output = Result<(), BoxError>> + Send,
    {
        let now = "SELECT (extract(epoch FROM clock_timestamp()) * 1000000)::int8";
        let now: i64 = sqlx::query_scalar(now).fetch_one(&self.pool).await?;
        let until = now.saturating_sub(i64::try_from(age.as_micros()).unwrap_or(i64::MAX));
        let (mut after, mut files) = (0, 0);
        loop {
            let mut on = self.pool.acquire().await?;
            let seals = self.seals_after(&mut on, after).await?;
            drop(on);
            let Some((last, _)) = seals.last() else {
                return Ok(files);
            };
            after = last.number;
            for (seal, archived) in seals {
                if archived.is_some_and(|said| self.keys.is_archived(&seal, &said)) {
                    continue;
                }
                if seal.last_at >= until {
                    return Ok(files);
                }
                self.archive_one(seal, &keep).await?;
                files += 1;
            }
        }
    }

    async fn archive_one<K, F>(&self, seal: Seal, keep: &K) -> Result<()>
    where
        K: Fn(File) -> F + Send + Sync,
        F: Future<Output = Result<(), BoxError>> + Send,
    {
        let number = seal.number;
        let mut on = self.pool.acquire().await?;
        let entries = self.of_seal(&mut on, number).await?;
        drop(on);
        let is_whole = self.keys.check(&seal).and_then(|()| seal.fits(&entries));
        is_whole.map_err(|why| {
            AuditError::Broken(Broken {
                seal: Some(number),
                why: why.to_owned(),
            })
        })?;
        let said = self.keys.archive(&seal);
        let file = File {
            name: format!("{}-audit-{number:012}.jsonl", self.names.prefix()),
            content: seal.file(&entries),
            seal,
        };
        keep(file).await.map_err(AuditError::Kept)?;
        let mut tx = self.pool.begin().await?;
        let delete = sqlx::query(self.sql.delete.clone()).bind(number);
        delete.execute(&mut *tx).await?;
        let archived = sqlx::query(self.sql.archived.clone()).bind(number);
        archived.bind(said).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
}
