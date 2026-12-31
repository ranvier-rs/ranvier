---
title: Using another database
description: Keep the journal in SQLite or any other database with transactions by implementing two small traits
---

If you use PostgreSQL, choose `PgStore`: a step can share its transaction (`step_tx`), and an execution can start inside
one of your transactions (`start_in`). For any other database there is `ShelfStore`. It keeps journals in any store that
saves string values under string keys and has transactions, and you implement how that is done.

The example is a program without a database server. The tea has to steep for three minutes, even if someone stops the
program in the meantime:

```sh
cargo run -p example-tea -- sencha
^C
cargo run -p example-tea -- sencha
```

The journal is in a SQLite file, so the second run continues where the first one stopped.

## Implementing a shelf

A `Shelf` begins transactions. A transaction reads a value by its key (`get`), returns a range of keys in order
(`range`), writes or deletes a key (`put`), and commits (`commit`):

```rust title="examples/tea/src/sqlite.rs" items="Shelf:File ShelfTransaction:Texts"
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
```

One table is enough, and your own tables can live next to it. `ShelfStore::on(shelf)` is then a store like the others:
`Client`, `Runner`, and the Inspector accept it, values can be encrypted, and a tenant can be required.

## What the database must guarantee

**Nothing a write transaction has read may change before it commits.** If another transaction changes a key it has
read, or adds a key in a range it has scanned, only one of the two may commit. Many databases guarantee less than that
unless you configure them to, and then an execution may advance twice. In SQLite, a write transaction that announces
itself at the beginning (`BEGIN IMMEDIATE`) is the only writer.

A database that allows several writers at a time has to lock what was read until the transaction ends, as
`SERIALIZABLE` does in MySQL. In PostgreSQL and CockroachDB, `SERIALIZABLE` is not enough: a transaction can still
commit after another one has changed what it read, as if it had come first. An execution could then start after you
have closed the store. Allow only one writer at a time there. In PostgreSQL, run `LOCK TABLE journal IN EXCLUSIVE MODE`
as the first statement of every write transaction.

**Keys are sorted by their bytes.** `Z` comes before `a`. If your database sorts text for human readers, give this
column a binary collation, such as `utf8mb4_bin` in MySQL.

**A transaction that conflicts with another one reports it** with `ShelfError::conflict()`, and Ranvier runs it again.
Any other error, `ShelfError::other(error)`, means that the database is unavailable. The error goes to your log, and
the caller receives `StoreError::Unavailable`. The same happens after ten seconds without a response; change that time
with `ShelfStore::timeout`.

**A transaction can be large.** It reads and writes in turns, a single value holds every value an execution needs to
continue, and an execution is deleted together with its children. Databases that allow only small transactions, or
need to know at the start what a transaction will touch, do not fit.

Do not guess whether your database does all this. `check_shelf`, from the `testing` feature, finds out:

```rust title="examples/tea/src/tests.rs" items="it_can_keep_journals"
#[tokio::test(flavor = "multi_thread")]
async fn it_can_keep_journals() {
    let place = Place::new();
    check_shelf(&File::open(&place.0).await.unwrap()).await;
}
```

It checks for the common mistakes and tells you which one it found. Run it against the same database, with the same
settings, as in production. [Testing workflows](/guides/testing/) shows how to crash your workflow at every point on
top of it.

## Differences from PgStore

- Steps with `step_tx` need `PgStore`.
- Several processes can share a shelf. A process learns of what another one has written within five seconds, not at
  once.
- Times come from the clock of each process, so the clocks should agree to within a second. Whether another runner is
  still alive does not depend on them.
- The executions of a runner that died are taken over 30 seconds after another process first sees its last sign of
  life. A process that has just started waits that long, too.
- To find executions by state or workflow, the store reads every execution, or every unfinished one. With millions of
  executions that takes a while.
