---
title: Audit log
description: Keep an audit log in your database, with proof that nobody has changed it since it was written
---

The journal records who started an execution and who made decisions about it, but only as long as you keep the
execution. Some records you must be able to show years later, to someone who does not simply trust you, such as an
auditor: who granted whom a role, who stopped the service, who tried something they were not allowed to do.
`ranvier-audit` keeps these records in two tables alongside your own, and proves that nobody has changed them since.

```rust title="examples/operate/src/main.rs" items="audit"
/// The log is stored next to the executions. Whoever has the key can seal, so keep the key out
/// of the database.
async fn audit(pool: PgPool) -> Result<Log> {
    let key = std::fs::read(std::env::var("AUDIT_KEY")?)?;
    let key = key.try_into().map_err(|_| "a key has 32 bytes")?;
    Ok(Log::create(pool, "operate_example", Keys::new("2027", key)).await?)
}
```

The key is 32 random bytes. Anyone who has it can create valid seals, so keep it where database administrators cannot
read it.

## Recording entries

```rust title="examples/operate/src/main.rs" items="grant"
/// Gives somebody a role. The change and its log entry are committed together or not at all.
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

The entry is saved if and only if the change is committed. The same works in a step that has a transaction:
`log.record(&mut tx, …)`. For events without a transaction, such as a refused login, use `log.write(entry)`.

Nobody can remove a sealed entry without the check finding out, not even you. So do not put passwords into an entry, or
anything a person may ask you to delete: record the account ID, not the name.

## Auditing operator actions

`Inspector::audited(log)` records every request to the [operations API](/guides/operators/) that would change something:
once before the change is made, and once with its result. Requests from people who are not allowed to make the change
are recorded too. If the entry cannot be written, nothing is changed. This needs the `inspector` feature of
`ranvier-audit`.

```rust title="examples/operate/src/service.rs" items="serve"
/// The operators have a port of their own, and can watch the service shut down. What they do
/// is recorded, and is still sealed after that.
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

If your application acts on executions in its own code, with `client.act` and similar calls, record the entry there.

## Verifying the log

`log.run(stop)` seals new entries every ten seconds. A seal holds a digest of its entries and the code (HMAC) of the seal
before it, and its own code is computed with the key. `log.check(&[])` reads everything and reports whatever has
changed (the empty slice means that no anchor is used; see below):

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

Operators can run the same check at `/v1/audit/check`, and search entries at `/v1/audit` by `target`, `subject`,
`tenant`, `what`, and `request`.

Entries up to the seal `archived_to` have been moved to [files](#archiving-old-entries): verify those with `Keys::check_file`.

Run the check regularly, and alert someone if `broken` is not empty or if `open_since` (when the oldest entry that is
not sealed yet was written) is long ago.

| Someone | Detected? |
|---|---|
| changes or deletes an entry that is sealed | Yes |
| does so in the ten seconds before it is sealed | No |
| deletes the latest seals along with their entries | Only with an anchor |
| also has the key, and rebuilds the whole chain | Only with an anchor |
| records an entry that is not true | No |

An `Anchor` keeps copies of the seals somewhere else: in a storage bucket whose objects cannot be deleted, or with
another company. Pass the seals it holds to `check`.

To make tampering harder in the first place, let your service only insert. That is enough for `record` and `write`; the
process that seals needs `SELECT`, `UPDATE`, and `INSERT` on both tables:

```sql
GRANT INSERT ON shop_audit TO shop_service;
```

If your service must not create tables, `Log::schema_sql("shop")` returns the SQL that creates them.

## Archiving old entries

`archive` hands entries older than the age you give to a function of yours, one file per seal, and deletes them once
that function returns `Ok`, which means that the file is safe. The seals stay in the database:

```rust title="examples/operate/src/main.rs" items="archive"
/// Archives entries older than a year into files. Returns how many there were.
async fn archive(log: &Log, folder: &str) -> Result<u32> {
    let year = Duration::from_secs(365 * 24 * 3600);
    let keep = async |file: File| {
        let path = Path::new(folder).join(&file.name);
        // Once this returns `Ok`, the entries are deleted. The file has to be safely stored by then.
        let mut to = tokio::fs::File::create(path).await?;
        to.write_all(&file.content).await?;
        Ok(to.sync_all().await?)
    };
    Ok(log.archive(year, keep).await?)
}
```

A file has one JSON object per line, the seal first. Years later, `Keys::check_file` can verify the file without the
database.

A new key is used for new seals: `Keys::new("2028", new).with("2027", old)`. Keep each old key as long as you keep the
files it sealed.
