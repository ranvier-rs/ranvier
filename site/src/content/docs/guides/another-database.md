---
title: A database of your choice
description: Keep the journal in SQLite or anything else that has transactions, with two small traits
---

If you have PostgreSQL, take `PgStore`: a step can share its transaction, and an execution can start in one of yours. For
anything else there is `ShelfStore`. It keeps journals in whatever can keep texts by their names, and you say how that is done.

The example is a program without a database server. Tea has to draw for three minutes, also if somebody stops the program
meanwhile:

```sh
cargo run -p example-tea -- sencha
^C
cargo run -p example-tea -- sencha
```

The journal is in a file with SQLite, and the second time it goes on where it was.

## A shelf

A `Shelf` begins transactions. A transaction gets a text by its name, gives some of them in order, keeps one, and commits:

```rust title="examples/tea/src/sqlite.rs" items="Shelf:File ShelfTransaction:Texts"
impl Shelf for File {
    type Transaction = Texts;

    async fn begin(&self, for_writing: bool) -> Result<Texts, ShelfError> {
        // There is only one at a time that writes. If it says so at the beginning, nothing can
        // change what it has read.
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

One table is enough, and yours can be next to it. `ShelfStore::on(shelf)` is then a store like the others: `Client`, `Runner` and
the Inspector take it, values can be encrypted, and tenants can be required.

## What it has to promise

**Nothing changes under a transaction that writes.** If another one changes what it has read, or adds something where it
has looked, only one of the two can be committed. Many databases do less than that unless you ask for it, and then an execution may
go on twice. In SQLite, a transaction that is going to write says so at the beginning, and there is no other one.

A database in which many can write at a time has to lock what was read until the end, as `SERIALIZABLE` does in MySQL. In PostgreSQL
and CockroachDB `SERIALIZABLE` is not enough: a transaction can be committed there after another one has changed what it has read, as
if it had come before. An execution could then begin after you have closed the store. Let only one write at a time there. In
PostgreSQL that is `LOCK TABLE journal IN EXCLUSIVE MODE` as the first statement of a transaction for writing.

**Names are in the order of their bytes.** `Z` comes before `a`. A database that sorts for people needs another collation for
this column, such as `utf8mb4_bin` in MySQL.

**A transaction that got into the way of another one says so,** with `ShelfError::conflict()`. It is done again. Any other error,
`ShelfError::other(error)`, means that the database is not there. It is in your log, and whoever has asked gets
`StoreError::Unavailable`. The same happens after ten seconds without an answer, which `ShelfStore::timeout` changes.

**A transaction can be large.** It reads and writes in turns, a text has all values that an execution goes on with, and an
execution is deleted together with its children. Databases that take only small transactions, or want to know at the beginning
what is in one, do not fit.

Do not guess whether yours does all this. `check_shelf`, with the feature `testing`, finds out:

```rust title="examples/tea/src/tests.rs" items="it_can_keep_journals"
#[tokio::test(flavor = "multi_thread")]
async fn it_can_keep_journals() {
    let place = Place::new();
    check_shelf(&File::open(&place.0).await.unwrap()).await;
}
```

It knows the usual mistakes, and says which one it is. Run it against the same database, with the same settings, as in production.
[Testing](/guides/testing/) shows how to let your workflow die at every place on top of it.

## What is different

- Steps with `step_tx` need `PgStore`.
- Several processes can share a shelf. One hears of what another one has written within five seconds, not at once.
- Times come from the clock of each process, so these should agree to a second. Whether another runner is still there does not
  depend on them.
- What a runner had that died is taken over 30 seconds after somebody else has seen it for the first time. A program that has just
  begun waits that long, too.
- To find executions by their state or their workflow, it looks at each one, or at each that has not ended. With millions of
  them that takes a while.
