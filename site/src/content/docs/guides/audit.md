---
title: Who did what
description: An audit log in your database, and proof that nobody has changed it since
sidebar:
  order: 15
---

The journal says who has started and decided what, as long as you keep the execution. Some things you have to be able to
show years later, to somebody who does not trust you: who has given whom a role, who has stopped the service, who has
tried to and was not allowed to. `ranvier-audit` keeps that in two tables next to your own, and proves that nobody has
changed it since.

```rust title="examples/operate/src/main.rs" items="audit"
/// Next to the executions. Whoever has the key can seal, so the database must not have it.
async fn audit(pool: PgPool) -> Result<Log> {
    let key = std::fs::read(std::env::var("AUDIT_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    Ok(Log::create(pool, "operate_example", Keys::new("2027", key)).await?)
}
```

The key is 32 random bytes. Whoever has it can make a proof, so keep it where those who administer the database cannot
read it.

## Writing

```rust title="examples/operate/src/main.rs" items="grant"
/// Gives somebody a role. The change and the entry about it are there together or not at all.
async fn grant(pool: &PgPool, log: &Log, by: &Caller, name: &str, role: &str) -> Result {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO operate_example_role (name, role) VALUES ($1, $2)
         ON CONFLICT (name) DO UPDATE SET role = excluded.role",
    )
    .bind(name)
    .bind(role)
    .execute(&mut *tx)
    .await?;
    let entry = Entry::new(by, "role.grant")
        .on(format!("person/{name}"))
        .detail(json!({"role": role}));
    log.record(&mut tx, entry).await?;
    tx.commit().await?;
    Ok(())
}
```

The entry is there if the change is. In a step with a transaction it is the same: `log.record(&mut tx, …)`. For
something that has no transaction, such as a login that was refused, there is `log.write(entry)`.

Nobody can take an entry out again, not even you. Do not put passwords into it, nor anything that a person may ask you to
forget: write the id of the account, and not the name.

## What operators do

`Inspector::audited(log)` writes down every request to the [operations API](/guides/operators/) that wants to change
something: once before it is done, and once with what came of it. Those of people who may not are there too. If it
cannot be written, nothing is changed. It needs the feature `inspector` of `ranvier-audit`.

```rust title="examples/operate/src/service.rs" items="serve"
/// The operators have a port of their own, and see how the service ends. What they do is
/// written down, and sealed also after that.
pub(crate) async fn serve<S: Store>(client: &Client<S>, config: &Config, audit: Log) -> Result {
    let telemetry = telemetry()?;
    telemetry.watch(client);
    let operators = std::fs::read_to_string(std::env::var("OPERATORS")?)?;
    let (runner, inspector) = parts(client, config, Credentials::read(&operators)?)?;
    let numbers = telemetry.clone();
    let inspector = inspector
        .audited(audit.clone())
        .metrics(move || numbers.prometheus());
    let operations = Server::bind(([127, 0, 0, 1], 9090), inspector)?;
    client.start(&refund(), "refund-1", &30).await?;

    let (serves, ends) = oneshot::channel::<()>();
    let seals = tokio::spawn(audit.run(async { _ = ends.await }));
    let service = Service::new().runner(runner).last(operations);
    let ended = service.run(terminated()).await;
    drop(serves);
    seals.await?;
    telemetry.shutdown().await?;
    Ok(ended?)
}
```

If your application decides about executions in its own code, with `client.act` and so on, write the entry there.

## The proof

`log.run(stop)` seals the new entries every ten seconds. A seal has a digest of its entries and the code of the seal
before it, and is signed with the key. `log.check(&[])` reads everything and says what is not as it was:

```sh
cargo run -p example-operate -- audit
```

```json
{
  "seals": 2,
  "entries": 4,
  "archived_to": null,
  "open": 0,
  "open_since": null,
  "broken": []
}
```

Operators can ask for the same at `/v1/audit/check`, and find entries at `/v1/audit`, by `target`, `subject`, `tenant`,
`what` and `request`.

The entries up to the seal `archived_to` are in [files](#keeping-it): check those with `Keys::check_file`.

Do this regularly, and tell somebody if `broken` is not empty or `open_since` is long ago.

| Somebody | Is it found? |
|---|---|
| changes or deletes an entry that is sealed | Yes |
| does so in the ten seconds before that | No |
| deletes the last seals with their entries | Only with an anchor |
| has the key as well, and makes everything anew | Only with an anchor |
| writes an entry that is not true | No |

An `Anchor` keeps the seals somewhere else: in a bucket whose objects cannot be deleted, or with another company. Give
what it has to `check`.

To make it harder in the first place, let your service only add. This is enough for `record` and `write`; the process
that seals needs `SELECT`, `UPDATE` and `INSERT` on both tables:

```sql
GRANT INSERT ON shop_audit TO shop_service;
```

`Log::schema_sql("shop")` is the SQL of the tables, if your service must not create any.

## Keeping it

`archive` gives entries that are older than you say to a function of yours, a file for each seal, and deletes them when
that has said that the file is safe. The seals stay in the database:

```rust title="examples/operate/src/main.rs" items="archive"
/// Puts what is older than a year into files. Gives how many that were.
async fn archive(log: &Log, folder: &str) -> Result<u32> {
    let year = Duration::from_secs(365 * 24 * 3600);
    let keep = async |file: File| {
        let path = Path::new(folder).join(&file.name);
        // Once this is `Ok` the entries are deleted. The file has to be safe by then.
        let mut to = tokio::fs::File::create(path).await?;
        to.write_all(&file.content).await?;
        Ok(to.sync_all().await?)
    };
    Ok(log.archive(year, keep).await?)
}
```

A file is one JSON a line, the seal first. `Keys::check_file` says years later whether it is as it was, without the
database.

A new key is for new seals: `Keys::new("2028", new).with("2027", old)`. Keep the old ones as long as the files.
