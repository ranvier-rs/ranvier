//! A file with SQLite as a shelf: one table with names and texts.

use ranvier::{Shelf, ShelfError, ShelfTransaction};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool};
use sqlx::{Sqlite, Transaction};
use std::path::Path;
use std::time::Duration;

/// The tables of the application can be in the same file.
#[derive(Clone)]
pub(crate) struct File(SqlitePool);

impl File {
    pub(crate) async fn open(path: &Path) -> sqlx::Result<Self> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            // Whoever reads is in nobody's way.
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(5));
        let pool = SqlitePool::connect_with(options).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS journal
             (name TEXT PRIMARY KEY, text TEXT NOT NULL) WITHOUT ROWID",
        )
        .execute(&pool)
        .await?;
        Ok(Self(pool))
    }
}

/// Somebody else is writing, and this one waited in vain.
fn failed(error: sqlx::Error) -> ShelfError {
    let code = error.as_database_error().and_then(|error| error.code());
    let code = code.and_then(|code| code.parse::<u32>().ok());
    // SQLITE_BUSY, and what it adds to say why.
    match code.is_some_and(|code| code & 0xff == 5) {
        true => ShelfError::conflict(),
        false => ShelfError::other(error),
    }
}

pub(crate) struct Texts(Transaction<'static, Sqlite>);

impl Shelf for File {
    type Transaction = Texts;

    async fn begin(&self, for_writing: bool) -> Result<Texts, ShelfError> {
        // SQLite allows one writer at a time. If a transaction says at the start that it will
        // write, nothing can change what it has read.
        let begun = match for_writing {
            true => self.0.begin_with("BEGIN IMMEDIATE").await,
            false => self.0.begin().await,
        };
        begun.map(Texts).map_err(failed)
    }
}

impl ShelfTransaction for Texts {
    async fn get(&mut self, name: &str) -> Result<Option<String>, ShelfError> {
        let query = sqlx::query_scalar("SELECT text FROM journal WHERE name = $1");
        let found = query.bind(name).fetch_optional(&mut *self.0).await;
        found.map_err(failed)
    }

    async fn range(
        &mut self,
        after: &str,
        before: &str,
        most: usize,
    ) -> Result<Vec<(String, String)>, ShelfError> {
        let query = sqlx::query_as(
            "SELECT name, text FROM journal WHERE name > $1 AND name < $2 ORDER BY name LIMIT $3",
        );
        let query = query.bind(after).bind(before).bind(most as i64);
        query.fetch_all(&mut *self.0).await.map_err(failed)
    }

    async fn put(&mut self, name: &str, text: Option<&str>) -> Result<(), ShelfError> {
        let query = match text {
            Some(text) => sqlx::query("INSERT OR REPLACE INTO journal VALUES ($1, $2)")
                .bind(name)
                .bind(text),
            None => sqlx::query("DELETE FROM journal WHERE name = $1").bind(name),
        };
        query.execute(&mut *self.0).await.map_err(failed)?;
        Ok(())
    }

    async fn commit(self) -> Result<(), ShelfError> {
        self.0.commit().await.map_err(failed)
    }
}
